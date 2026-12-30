#!/bin/sh
# Install the generic Denial gamepad service on the tablet (run as root from this directory).
#   /usr/local/bin/denial-gamepad
#   /etc/systemd/user/denial-gamepad.service      (user unit for yatli's user manager)
#   /etc/udev/rules.d/70-denial-gamepad.rules     (input/uinput access for the session user)
# Uses the prebuilt aarch64 binary from ./bin (override with BIN=...).
set -e
cd "$(dirname "$0")"
BIN=${BIN:-./bin/denial-gamepad}
USER_NAME=${USER_NAME:-yatli}
UID_NUM=$(id -u "$USER_NAME")
if ! id -nG "$USER_NAME" | tr ' ' '\n' | grep -qx input; then
    echo "NOTE: $USER_NAME is not in group 'input'; relying on udev uaccess ACLs for evdev/uinput" >&2
fi
test -x "$BIN"
install -Dm755 "$BIN" /usr/local/bin/denial-gamepad
install -Dm644 denial-gamepad.service /etc/systemd/user/denial-gamepad.service
install -Dm644 70-denial-gamepad.rules /etc/udev/rules.d/70-denial-gamepad.rules
udevadm control --reload-rules
udevadm trigger --subsystem-match=misc --sysname-match=uinput || true
udevadm trigger --subsystem-match=input || true
sync
if [ -d "/run/user/$UID_NUM" ]; then
    runuser -u "$USER_NAME" -- env HOME="/home/$USER_NAME" XDG_RUNTIME_DIR="/run/user/$UID_NUM" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$UID_NUM/bus" \
        systemctl --user daemon-reload
    runuser -u "$USER_NAME" -- env HOME="/home/$USER_NAME" XDG_RUNTIME_DIR="/run/user/$UID_NUM" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$UID_NUM/bus" \
        systemctl --user enable --now denial-gamepad.service
    runuser -u "$USER_NAME" -- env HOME="/home/$USER_NAME" XDG_RUNTIME_DIR="/run/user/$UID_NUM" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$UID_NUM/bus" \
        systemctl --user --no-pager --full status denial-gamepad.service || true
else
    echo "User manager for $USER_NAME is not running; enable later with:"
    echo "  systemctl --user daemon-reload && systemctl --user enable --now denial-gamepad.service"
fi
echo GAMEPAD_SERVICE_INSTALL_OK
