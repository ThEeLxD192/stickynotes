# stickynotes

Notes with text and images for Hyprland, in Rust with egui, drawn straight on
Wayland (no winit): a floating panel with all the notes, and single notes
stuck on the desktop with layer-shell.

The interface is in Spanish; below, its labels are quoted as they appear,
with their meaning in parentheses.

## Usage

It uses [egui-wayland](https://github.com/ThEeLxD192/egui-wayland) by path:
clone it next to this folder.

```sh
cargo build --release
install -Dm755 target/release/stickynotes ~/.local/bin/stickynotes
```

```sh
stickynotes                # opens the notes panel
stickynotes toggle         # opens it, or closes it if it is open
stickynotes new            # creates a note and opens it
stickynotes open <id>      # opens note <id> (the file name without .md)
stickynotes desktop        # shows the desktop notes, without the panel
stickynotes quit           # closes the panel and the desktop notes
stickynotes list --json    # lists the notes: [{id, title, modified, desktop}]
```

To have the desktop notes appear when you log in:

```ini
# hyprland.conf
exec-once = stickynotes desktop
```

or, with the Lua config and uwsm:

```lua
-- hyprland.lua
hl.on("hyprland.start", function ()
    hl.exec_cmd("uwsm app -- stickynotes desktop")
end)
```

Without this, after a restart the desktop notes don't show until the panel
is opened.

Hyprland animates every position change of a layer-shell surface (with the
`layersIn` curve), so a dragged panel or note trails behind the cursor. To
have them follow the mouse without lag, turn their animations off (the fade
when opening and closing goes too):

```lua
-- hyprland.lua
hl.layer_rule({
    name   = "stickynotes",
    match  = { namespace = "stickynotes.*" }, -- the panel and the desktop notes
    no_anim = true,
})
```

Notes open in a floating panel above the windows of the focused monitor. It
moves by dragging its top bar and resizes from the right edge, the bottom
edge or the corner; its position and size are saved in
`$XDG_STATE_HOME/stickynotes/panel.json` (the first time it opens centered).
It is a layer-shell surface. It takes the keyboard when it opens and when you
click it; the other windows stay usable (for example, to drag images from
Dolphin). `Esc` or "Cerrar" (Close) closes it (saving first).

There is a single instance: if one is running (with the panel, or with only
desktop notes), commands reach it through `$XDG_RUNTIME_DIR/stickynotes.sock`
(or `$STICKYNOTES_SOCKET`). That is how the
[bar](https://github.com/ThEeLxD192/bar) uses it (its notes button). Next to
the socket sits `stickynotes.lock`: with it, two `stickynotes` started at the
same instant don't both stay open; the second hands its command to the first.

If a monitor's resolution, scale or bars change, the panel and the desktop
notes adjust to it, and go back to where they were when it returns.

`stickynotes --snapshot file.png` draws the panel off screen and saves it,
to check how it looks without opening it (`--snapshot-note <id> file.png`
does a desktop note).

## Note list

- The search box (`Ctrl+F`) looks in the title and the text, ignoring case
  and accents ("cancion" finds "Canción"); when the text matches, it shows
  the line. `Esc` clears it.
- The arrows button sorts by last edit, creation or title.
- Right click on a note: pin it to the top, put it on the desktop, see its
  older versions or move it to the trash.
- "Papelera" (Trash), at the bottom: the deleted notes, with their text;
  they can be restored (with their images) or deleted for good, one or all.
  When a note is deleted, the panel offers "Deshacer" (Undo) for a few
  seconds.

## Format

Text is written in markdown and styled as you type (headings, **bold**,
*italics*, `code`, lists, tasks `- [ ]`, quotes, links, `==highlight==`,
color). The symbols (`**`, `#`, the color tags, a link's address) are in the
file but never shown, not even with the cursor inside or while selecting.
When editing they behave as if they weren't there: the arrows skip them,
`Backspace` and `Delete` remove the next letter and not a symbol, and if you
delete all the text of a bold (or other format) its symbols go with it. The
one exception is a link's address: it shows, dimmed, while the cursor is in
it (the link button leaves the cursor there to type it). A list's `-` shows
as `•`. There is no need to type them: the note's top bar and the shortcuts
add and remove them around the selection, or around the word at the cursor
when nothing is selected.

| Shortcut | |
|---|---|
| `Ctrl+B` / `Ctrl+I` | bold / italics |
| `Ctrl+Shift+X` | strikethrough |
| `Ctrl+Shift+H` | highlight (`==text==`, as in Obsidian) |
| `Ctrl+E` | code |
| `Ctrl+K` | link |
| `Ctrl+1` `Ctrl+2` `Ctrl+3` / `Ctrl+0` | heading / normal text |
| `Ctrl+Shift+L` / `Ctrl+Shift+O` | list / numbered list |
| `Ctrl+Shift+T` | task; `Ctrl+Enter` marks it done or pending |
| `Ctrl+Shift+Q` | quote |
| `Ctrl+Z` / `Ctrl+Shift+Z` (or `Ctrl+Y`) | undo / redo |

The text color ("A" button) is saved as the HTML Obsidian understands,
`<span style="color:#f38ba8">text</span>`; the tags are hidden like the other
symbols.

Undo covers the whole note: text, format, and images pasted, moved, resized
or removed. Text typed in one go counts as one step.

Images:

- `Ctrl+V` with a copied image (a screenshot, from a browser) or with images
  copied in the file manager pastes it at the cursor (if it is slow to
  arrive, where the cursor was when `Ctrl+V` was pressed). `Ctrl+Shift+V`
  always pastes as text (with copied files, their paths).
- Images dragged from the file manager drop where the mouse pointer is.
- Dragging an image moves it elsewhere in the note.
- The handle at the bottom right corner resizes it. The width is saved as in
  Obsidian (`![|300](file.png)`); right click → "Tamaño original" (Original
  size) removes it.
- Clicking an image selects it: `Delete`/`Backspace` removes it, `Ctrl+C`
  copies it, the arrows or `Enter` go back to the text. Right click: copy,
  open or remove.
- The arrows, `Backspace` and `Delete` at the edge of a text block move to
  the image next to it.

Shortcuts: `Ctrl+N` new note, `Ctrl+S` save now, `Esc` close the panel (if an
image is selected, it first deselects it). Notes also save on their own
0.8 s after you stop typing.

## Desktop notes

"En el escritorio" (On the desktop), in the panel's bar or on right click in
the list, sticks the note on the desktop: above the wallpaper and below the
windows, on its monitor. You type in it directly (with a reduced format bar
while it has the keyboard), move it by its header and resize it from its
edges. At the top right: its color, open it in the panel, and take it off
the desktop (the note stays in the list, and if it is put back it returns
with the same color, size and place).

Where each one is, on which monitor and in which color is saved in
`$XDG_STATE_HOME/stickynotes/desktop.json` (and the same for those taken
off, for when they come back). State files are written whole or not at all:
a power cut or a restart in the middle of a write doesn't leave them empty.
If a note's monitor is unplugged, the note moves to another and goes back
when it is plugged in again. It only takes the keyboard with the mouse over
it or while you type in it, so appearing at login doesn't steal focus from
anything.

The process keeps running while there are notes on the desktop, even with
the panel closed. The panel uses the layer-shell namespace `stickynotes`;
the desktop notes, `stickynotes-desktop`.

## Changes made outside the app

If a note is edited elsewhere (Obsidian, git, Syncthing, or the same note
open in the panel and on the desktop), the app notices within a couple of
seconds and shows the new text. If you also had unsaved changes, it
overwrites nothing: it stops saving and asks whether to keep your version or
load the one on disk (reloading can be undone too, and the app says so when
it happens). Until you choose, no other note can be opened; if the app closes
first (on quit, on shutdown), your version is saved as a new note, with a
line at the end explaining why.

## Where the notes are kept

`$XDG_DATA_HOME/stickynotes/notes/<id>.md` (usually
`~/.local/share/stickynotes/notes/`). They are plain markdown: the folder can
be opened as an Obsidian vault or synced with Syncthing or git. Images are
copied to `notes/attachments/<id>/` and the note links them with
`![](attachments/<id>/file.png)`. Deleted notes (with their images) go to
`notes/.trash/`, with their links adjusted so they show there too.

Older versions: before a note changes, its text on disk is saved to
`notes/.history/<id>/<date>.md`, at most once every 10 minutes and up to 30
per note (the oldest are deleted). Right click on the note → "Versiones
anteriores…" (Older versions) opens that folder. Deleting a note for good
also deletes its versions. Like `.trash`, Obsidian doesn't show it.

What belongs to this computer and not to the notes stays in
`$XDG_STATE_HOME/stickynotes/`: `panel.json` (where the panel is),
`list.json` (pinned notes and order) and `desktop.json` (notes on the
desktop).

## Colors

It takes the palette that the bar's `set-wallpaper.sh` writes to
`$XDG_STATE_HOME/wallpaper-theme/colors.json`, and updates on its own when
the wallpaper changes.

## Code

- Wayland backend (smithay-client-toolkit + wgpu): the
  [egui-wayland](https://github.com/ThEeLxD192/egui-wayland) library, shared
  with the bar, `launcher` and `notifications`, adapted from
  [wayapp](https://github.com/Ciantic/wayapp) 0.4.1, MIT (its notice is in
  that library's `LICENSE`). A fix there reaches all of them on rebuild.
- `src/store.rs`: notes, images and trash on disk.
- `src/session.rs`: an open note and its file: saving without overwriting
  changes made elsewhere, reloading, conflicts.
- `src/doc.rs`: the note as text and image blocks, and its markdown.
- `src/editor.rs`: the block editor.
- `src/history.rs`: undo and redo.
- `src/format.rs`: the format bar and its shortcuts.
- `src/markdown.rs`: markdown styling as you type.
- `src/hidden.rs`: editing with the symbols hidden (arrows, deleting).
- `src/icons.rs`: drawn icons (not tied to the fonts).
- `src/images.rs`, `src/clipboard.rs`: image loading and the image clipboard
  (`wl-paste`/`wl-copy`). Text is copied and pasted through the same
  `wl_data_device` that receives dragged files: the compositor hands a drag
  to only one per client.
- `src/ipc.rs`: single instance and commands from another invocation.
- `src/theme.rs`: wallpaper colors.
- `src/fonts.rs`: system fonts.
- `src/panel.rs`: position and size of a layer-shell surface (the panel or a
  desktop note: they move and resize themselves, following the mouse's
  relative motion).
- `src/ui.rs`: the panel.
- `src/desktop.rs`: the desktop notes.
- `src/main.rs`: the main loop, owner of every surface.
- `--snapshot`: the panel drawn off screen (`egui_wayland::snapshot`).
