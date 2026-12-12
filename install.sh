#!/bin/sh
# Builds Origin and installs it for the current user (no root needed):
# binary, application menu entry and icon.
set -eu
cd "$(dirname "$0")"

cargo build --release

data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps" \
    "$data/icons/hicolor/256x256/apps"
install -m 755 target/release/origin "$bin/origin"
install -m 644 assets/icons/folder_dark.svg "$data/icons/hicolor/scalable/apps/origin.svg"
install -m 644 assets/icons/folder_dark_256.png "$data/icons/hicolor/256x256/apps/origin.png"

cat > "$data/applications/origin.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Origin
Comment=File manager
Exec="$bin/origin" %f
Icon=origin
Terminal=false
Categories=System;FileTools;FileManager;
MimeType=inode/directory;
StartupWMClass=origin
EOF

# Programs such as browsers ask the session bus for "Show in folder". Whoever
# owns org.freedesktop.FileManager1 answers. Dolphin ships a service file for
# that name; a file of the same name in the user's folder replaces it, so that
# Origin is started instead when nobody has the name.
mkdir -p "$data/dbus-1/services"
rm -f "$data/dbus-1/services/org.freedesktop.FileManager1.service"
cat > "$data/dbus-1/services/org.kde.dolphin.FileManager1.service" <<SERVICE
[D-BUS Service]
Name=org.freedesktop.FileManager1
Exec=$bin/origin
SERVICE
# Make a running session bus read it.
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true

# Folders open in Origin by default.
# `xdg-mime` needs `qtpaths` on KDE; `gio` does the same without it.
xdg-mime default origin.desktop inode/directory 2>/dev/null \
    || gio mime inode/directory origin.desktop >/dev/null

# Save and open dialogs of browsers and other programs come from the desktop
# portal. Origin registers as a FileChooser backend; KDE's own dialog stays
# listed second, so it takes over when Origin does not answer.
config="${XDG_CONFIG_HOME:-$HOME/.config}"
mkdir -p "$data/xdg-desktop-portal/portals" "$config/xdg-desktop-portal"
cat > "$data/xdg-desktop-portal/portals/origin.portal" <<PORTAL
[portal]
DBusName=org.freedesktop.impl.portal.desktop.origin
Interfaces=org.freedesktop.impl.portal.FileChooser
UseIn=KDE
PORTAL
cat > "$data/dbus-1/services/org.freedesktop.impl.portal.desktop.origin.service" <<SERVICE
[D-BUS Service]
Name=org.freedesktop.impl.portal.desktop.origin
Exec=$bin/origin --portal-service
SERVICE
# A user file replaces the system one, so the system entries are repeated.
if [ ! -e "$config/xdg-desktop-portal/kde-portals.conf" ]; then
    cat > "$config/xdg-desktop-portal/kde-portals.conf" <<CONF
[preferred]
default=kde
org.freedesktop.impl.portal.Settings=kde;gtk;
org.freedesktop.impl.portal.Secret=kwallet
org.freedesktop.impl.portal.Notification=plasmanotify
org.freedesktop.impl.portal.FileChooser=origin;kde
CONF
fi
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true

echo "Installed. Origin is in the application menu and opens folders."
