#!/bin/sh
set -eu
label=dev.catanna.cockpit
launchctl bootout "gui/$(id -u)/$label" 2>/dev/null || true
rm -f "$HOME/Library/LaunchAgents/$label.plist" "$HOME/.cargo/bin/cockpit"
rm -rf "$HOME/Applications/Cockpit Builder.app"
echo "cockpit agent removed"
