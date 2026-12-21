#!/usr/bin/env bash
# Make this Linux adapter connectable under the name the pump looks for, so the
# Mac's scan can pick it out (bluest identifies devices on macOS by a CoreBluetooth
# UUID; the advertised local name is the only handle a script has).
#
#   l2cap-rig/linux-advertise.sh [NAME]      # default name: l2cap-sink
#   l2cap-rig/linux-advertise.sh --off       # stop advertising again
#
# bluez registers no advertisement until one is configured: `menu advertise`
# opens bluez's default advertisement, `back` leaves the submenu, and
# `advertise on` registers it. The name the Mac sees is the adapter's alias.
#
# NOT RUN where this was written: that host's adapter belongs to other lanes'
# Bluetooth runs. The sequence is bluez's documented one for its default
# advertisement; the first run on a free adapter completes this note.
set -euo pipefail

if [ "${1:-}" = "--off" ]; then
    bluetoothctl advertise off >/dev/null 2>&1 || true
    bluetoothctl discoverable off >/dev/null 2>&1 || true
    echo "advertising off"
    exit 0
fi

NAME="${1:-l2cap-sink}"
bluetoothctl system-alias "$NAME" >/dev/null
printf 'menu advertise\nback\nadvertise on\n' | bluetoothctl >/dev/null
bluetoothctl show | grep -E 'Name:|Discoverable:|DiscoverableTimeout|Advertising' || true
echo "advertising as '$NAME'; stop with: $0 --off"
