# stickynotes

Notas con texto e imágenes para Hyprland, en Rust con egui, dibujado directo
sobre Wayland (sin winit): un panel flotante con todas las notas, y notas
sueltas pegadas en el escritorio con layer-shell.

## Uso

Usa [egui-wayland](https://github.com/ThEeLxD192/egui-wayland) por ruta:
clónalo junto a esta carpeta.

```sh
cargo build --release
install -Dm755 target/release/stickynotes ~/.local/bin/stickynotes
```

```sh
stickynotes                # abre el panel de notas
stickynotes toggle         # lo abre, o lo cierra si ya está abierto
stickynotes new            # crea una nota y la abre
stickynotes open <id>      # abre la nota <id> (el nombre del archivo sin .md)
stickynotes desktop        # muestra las notas del escritorio, sin el panel
stickynotes quit           # cierra el panel y las notas del escritorio
stickynotes list --json    # lista las notas: [{id, title, modified, desktop}]
```

Para que las notas del escritorio aparezcan al iniciar sesión:

```ini
# hyprland.conf
exec-once = stickynotes desktop
```

o, con la configuración en Lua y uwsm:

```lua
-- hyprland.lua
hl.on("hyprland.start", function ()
    hl.exec_cmd("uwsm app -- stickynotes desktop")
end)
```

Sin esto, tras reiniciar las notas del escritorio no salen hasta que se abre
el panel.

Hyprland anima cada cambio de posición de una capa layer-shell (con la
curva de `layersIn`), así que al arrastrar el panel o una nota va detrás del
cursor. Para que sigan al ratón sin retraso, quítales las animaciones (también
se pierde el fundido al abrir y cerrar):

```lua
-- hyprland.lua
hl.layer_rule({
    name   = "stickynotes",
    match  = { namespace = "stickynotes.*" }, -- el panel y las notas del escritorio
    no_anim = true,
})
```

Las notas se abren en un panel flotante sobre las ventanas del monitor
enfocado. Se mueve arrastrando la barra de arriba y cambia de tamaño desde el
borde derecho, el de abajo o la esquina; la posición y el tamaño se guardan en
`$XDG_STATE_HOME/stickynotes/panel.json` (la primera vez abre centrado). Es
una superficie layer-shell. Toma el teclado al abrirse y cuando le haces clic; las demás
ventanas siguen usables (por ejemplo, para arrastrar imágenes desde Dolphin).
`Esc` o "Cerrar" lo cierran (antes guarda).

Solo hay una instancia: si ya está corriendo (con el panel o solo con notas en
el escritorio), los comandos le llegan por `$XDG_RUNTIME_DIR/stickynotes.sock` (o
`$STICKYNOTES_SOCKET`). Así lo usa la [barra](https://github.com/ThEeLxD192/bar)
(su botón de notas). Junto al socket queda
`stickynotes.lock`: con él, dos `stickynotes` lanzados en el mismo instante no
quedan abiertos los dos; el segundo le pasa su comando al primero.

Si cambia la resolución, la escala o las barras de un monitor, el panel y las
notas del escritorio se acomodan a él, y al volver vuelven a donde estaban.

`stickynotes --snapshot archivo.png` dibuja el panel fuera de pantalla y lo
guarda, para revisar cómo se ve sin abrirlo (`--snapshot-note <id>
archivo.png`, una nota del escritorio).

## Lista de notas

- El buscador (`Ctrl+F`) busca en el título y en el texto, sin importar
  mayúsculas ni acentos ("cancion" encuentra "Canción"); si coincide el
  texto, muestra la línea. `Esc` lo vacía.
- El botón de flechas ordena por última edición, creación o título.
- Clic derecho en una nota: fijarla arriba, ponerla en el escritorio, ver
  sus versiones anteriores o moverla a la papelera.
- "Papelera", abajo: las notas borradas, con su texto; se restauran (con sus
  imágenes) o se eliminan para siempre, una o todas. Al borrar una nota, el
  panel ofrece "Deshacer" unos segundos.

## Formato

El texto se escribe en markdown y se ve con estilo al vuelo (títulos,
**negritas**, *cursivas*, `código`, listas, tareas `- [ ]`, citas, enlaces,
`==resaltado==`, color). Los símbolos (`**`, `#`, las etiquetas de
color, la dirección de un enlace) están en el archivo pero nunca se ven, ni
con el cursor dentro ni al seleccionar. Al editar se comportan como si no
estuvieran: las flechas los saltan, `Backspace` y `Supr` borran la letra de al
lado y no un símbolo, y si borras todo el texto de una negrita (o de otro
formato) sus símbolos se van con él. La única excepción es la dirección de
un enlace: se ve, atenuada, mientras el cursor está en ella (el botón de
enlace lo deja ahí para escribirla). El `-` de una lista se ve como `•`. No hace falta
escribirlos: la barra de arriba de la nota y los atajos los ponen y los
quitan sobre la selección, o sobre la palabra del cursor si no hay selección.

| Atajo | |
|---|---|
| `Ctrl+B` / `Ctrl+I` | negrita / cursiva |
| `Ctrl+Shift+X` | tachado |
| `Ctrl+Shift+H` | resaltado (`==texto==`, como Obsidian) |
| `Ctrl+E` | código |
| `Ctrl+K` | enlace |
| `Ctrl+1` `Ctrl+2` `Ctrl+3` / `Ctrl+0` | título / texto normal |
| `Ctrl+Shift+L` / `Ctrl+Shift+O` | lista / lista numerada |
| `Ctrl+Shift+T` | tarea; `Ctrl+Enter` la marca hecha o pendiente |
| `Ctrl+Shift+Q` | cita |
| `Ctrl+Z` / `Ctrl+Shift+Z` (o `Ctrl+Y`) | deshacer / rehacer |

El color del texto (botón "A") se guarda como el HTML que entiende Obsidian,
`<span style="color:#f38ba8">texto</span>`; las etiquetas no se ven, como
los demás símbolos.

Deshacer abarca toda la nota: texto, formato, imágenes pegadas, movidas,
redimensionadas o quitadas. Lo escrito de corrido cuenta como un paso.

Imágenes:

- `Ctrl+V` con una imagen copiada (captura, navegador) o con imágenes
  copiadas en el gestor de archivos la pega donde está el cursor (si tarda
  en llegar, donde estaba al pulsar `Ctrl+V`). `Ctrl+Shift+V` pega siempre
  como texto (con archivos copiados, sus rutas).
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

Atajos: `Ctrl+N` nueva nota, `Ctrl+S` guardar ya, `Esc` cerrar el panel (si
hay una imagen seleccionada, primero la deselecciona) (de todos modos se guarda
solo 0.8 s después de dejar de escribir).

## Notas en el escritorio

"En el escritorio" (en la barra del panel o con clic derecho en la lista)
pega la nota en el escritorio: encima del wallpaper y debajo de las
ventanas, en su monitor. Se escribe en ella directamente (con una barra de
formato reducida mientras tiene el teclado), se mueve desde su cabecera y
cambia de tamaño desde los bordes. Arriba a la derecha: su color, abrirla en
el panel y quitarla del escritorio (la nota sigue en la lista, y si se
vuelve a poner sale con el mismo color, tamaño y lugar).

Dónde está cada una, en qué monitor y de qué color se guarda en
`$XDG_STATE_HOME/stickynotes/desktop.json` (y lo mismo de las que se quitaron,
para cuando vuelvan). Los archivos de estado se escriben enteros o nada: un
apagón o un reinicio a mitad de una escritura no los deja vacíos. Si su monitor se desconecta, la
nota pasa a otro y vuelve cuando se reconecta. Solo toma el teclado con el
ratón encima o mientras escribes en ella, así que aparecer al iniciar sesión
no le quita el foco a nada.

El proceso sigue corriendo mientras haya notas en el escritorio, aunque se
cierre el panel. El panel usa el namespace de layer-shell `stickynotes`; las
notas del escritorio, `stickynotes-desktop`.

## Cambios fuera de la app

Si una nota se edita en otro lado (Obsidian, git, Syncthing, o la misma nota
abierta en el panel y en el escritorio), la app lo nota en un par de segundos
y muestra el texto nuevo. Si también tenías cambios sin guardar, no
sobrescribe nada: deja de guardar y pregunta si quedarte con tu versión o
cargar la del disco (la recarga también se puede deshacer, y la app avisa al
hacerlo). Mientras no eliges, no se puede abrir otra nota; si la app se
cierra antes (al salir, al apagar), tu versión se guarda como una nota nueva,
con una línea al final que lo explica.

## Dónde quedan las notas

`$XDG_DATA_HOME/stickynotes/notes/<id>.md` (normalmente
`~/.local/share/stickynotes/notes/`). Son markdown normal: la carpeta se puede
abrir como vault de Obsidian o sincronizar con Syncthing o git. Las imágenes
se copian a `notes/attachments/<id>/` y la nota las enlaza con
`![](attachments/<id>/archivo.png)`. Las notas borradas (con sus imágenes) van
a `notes/.trash/`, con los enlaces ajustados para que también se vean ahí.

Versiones anteriores: antes de que una nota cambie, su texto en disco se
guarda en `notes/.history/<id>/<fecha>.md`, como mucho una vez cada 10
minutos y hasta 30 por nota (se borran las más viejas). Clic derecho en la
nota → "Versiones anteriores…" abre esa carpeta. Al eliminar una nota para
siempre se borran también sus versiones. Como `.trash`, Obsidian no la
muestra.

Lo que es de este equipo y no de las notas queda en
`$XDG_STATE_HOME/stickynotes/`: `panel.json` (lugar del panel), `list.json`
(notas fijadas y orden) y `desktop.json` (notas en el escritorio).

## Colores

Toma la paleta que `set-wallpaper.sh` (de la barra) escribe en
`$XDG_STATE_HOME/wallpaper-theme/colors.json` y se actualiza sola al cambiar
de wallpaper.

## Código

- Backend Wayland (smithay-client-toolkit + wgpu): la biblioteca
  [egui-wayland](https://github.com/ThEeLxD192/egui-wayland), compartida con
  la barra, `launcher` y `notifications`, adaptada de
  [wayapp](https://github.com/Ciantic/wayapp) 0.4.1, MIT (su aviso está en el
  `LICENSE` de esa biblioteca). Un arreglo ahí llega a todas al recompilar.
- `src/store.rs`: notas, imágenes y papelera en disco.
- `src/session.rs`: una nota abierta y su archivo: guardar sin pisar cambios
  hechos fuera, recargar, conflictos.
- `src/doc.rs`: la nota como bloques de texto e imagen, y su markdown.
- `src/editor.rs`: el editor por bloques.
- `src/history.rs`: deshacer y rehacer.
- `src/format.rs`: la barra de formato y sus atajos.
- `src/markdown.rs`: estilo markdown al vuelo.
- `src/hidden.rs`: editar con los símbolos ocultos (flechas, borrar).
- `src/icons.rs`: iconos dibujados (no dependen de las fuentes).
- `src/images.rs`, `src/clipboard.rs`: carga de imágenes y portapapeles de
  imágenes (`wl-paste`/`wl-copy`). El texto se copia y pega por el mismo
  `wl_data_device` que recibe los archivos arrastrados: el compositor entrega
  el arrastre a uno solo por cliente.
- `src/ipc.rs`: instancia única y comandos desde otra invocación.
- `src/theme.rs`: colores del wallpaper.
- `src/fonts.rs`: fuentes del sistema.
- `src/panel.rs`: posición y tamaño de una superficie layer-shell (el panel
  o una nota del escritorio: se mueven y cambian de tamaño solas, siguiendo
  el movimiento relativo del ratón).
- `src/ui.rs`: el panel.
- `src/desktop.rs`: las notas del escritorio.
- `src/main.rs`: el bucle principal, dueño de todas las superficies.
- `--snapshot`: el panel dibujado fuera de pantalla (`egui_wayland::snapshot`).
