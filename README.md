# Origin

A fast native Linux file manager built with Rust and egui, with a Finder-like
look and its own folder icon.

## Run

```sh
cargo run --release
```

`origin [folder]` opens a folder (default: your home folder).

## Install (current user only)

```sh
./install.sh
```

Installs the binary to `~/.local/bin` and adds the menu entry and icon.

## Features

- Finder-style window: own title bar, window buttons left or right, floating
  sidebar, flat toolbar, path bar and status bar, light and dark mode
- German and English (follows the system, switchable in the "…" menu)
- Four views: icons, list (folders open in place, with sizes), columns (with preview) and gallery
- Preview pane (Ctrl+Shift+P)
- Ctrl + mouse wheel zooms every view (no slider)
- Quick Look (Space) for pictures, videos, PDFs and text
- Own artwork for special folders, file types, trash and drives; folders with
  pictures show them
- Sidebar: your places (drag folders in, drag to reorder; starts as Dolphin's
  list), network shares, recent files and places, all disks with fill level
- Handles "Show in folder" from browsers (D-Bus `org.freedesktop.FileManager1`) and opens folders by default
- Save and open dialogs of browsers and other programs (xdg-desktop-portal FileChooser backend, KDE dialog as fallback)
- Preview pane with dates, size, dimensions, duration, pages
- Drag and drop inside Origin and with other applications (Wayland)
- Disks are mounted and unlocked with the desktop's own password dialog
- Split view (F3), tabs, new window, batch rename, "Open With", "Put Back" from the Trash
- Drag a rectangle over empty space to select
- Search in the current folder or everywhere, with results as they are found
- Context menu in the order of Dolphin; Create New, paste clipboard contents as a file, links
- Copy, cut, paste, duplicate, rename; compress to ZIP, 7z, tar.gz, tar.xz; extract those and RAR
- Real language logos on file icons
- Asks what to do with names that already exist: replace (the old one goes to the Trash), skip or keep both
- Progress bar with bytes and time left
- One Trash view for your home and all drives (also where a drive's top folder is not writable: it uses your own folder on that drive), with undo, "Put Back" and "Empty Trash"; permanent delete with confirmation
- Nothing is overwritten without asking

## Shortcuts

As in Finder, **Enter renames**; open with Ctrl+O, Ctrl+Down or double click.

| Keys | Action |
| --- | --- |
| Ctrl+O, Ctrl+Down | Open |
| Space | Quick Look |
| Enter, F2 | Rename |
| Alt+Left, Alt+Right, Ctrl+Up, Backspace | Back, forward, up |
| Ctrl+1 to Ctrl+4 | Icons, list, columns, gallery |
| Ctrl+L | Type a path |
| Ctrl+F, Esc | Search, close search |
| Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+D | Copy, cut, paste, duplicate |
| Ctrl+Z | Restore what was last trashed |
| Del, Shift+Del | Trash, delete permanently |
| Ctrl+Shift+N | New folder |
| Ctrl+T, Ctrl+W, Ctrl+Tab | New tab, close tab, next tab |
| F3 | Split view on/off |
| Ctrl+Alt+C | Copy path |
| Ctrl+A, Ctrl+H, F5 | Select all, hidden files, refresh |
| Ctrl+I | Get Info |
| Right, Left (list view) | Open, close a folder |
| Ctrl+wheel, Ctrl +/-, Ctrl+0 | Zoom, reset zoom |

## Known limitations

- "Network" lists connected shares only; it does not browse the network.
- On X11, files can be dropped into Origin but not dragged out of it.
- Closing the window cancels running copy and move operations.
- Video and PDF previews need `ffmpegthumbnailer` and `pdftoppm`; extra archive formats need `bsdtar`; "Disk Usage Statistics" needs Filelight.
- No keyword tags and no KDE activities in the context menu.
- Split view is shared by all tabs.
