#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
label=dev.catanna.cockpit
agent="$HOME/Library/LaunchAgents/$label.plist"
domain="gui/$(id -u)"
cargo install --quiet --locked --force --path crates/cockpit-agent
identity=$(security find-identity -v -p codesigning | grep -v REVOKED | awk '/[0-9A-F]{40}/ {print $2; exit}')
codesign --force --identifier "$label" --sign "${identity:--}" "$HOME/.cargo/bin/cockpit"
mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
cat > "$agent" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key><string>$label</string>
	<key>ProgramArguments</key><array><string>$HOME/.cargo/bin/cockpit</string><string>run</string></array>
	<key>RunAtLoad</key><true/>
	<key>KeepAlive</key><true/>
	<key>ProcessType</key><string>Interactive</string>
	<key>StandardOutPath</key><string>$HOME/Library/Logs/cockpit.log</string>
	<key>StandardErrorPath</key><string>$HOME/Library/Logs/cockpit.log</string>
</dict>
</plist>
PLIST
launchctl bootout "$domain/$label" 2>/dev/null && sleep 1 || true
launchctl bootstrap "$domain" "$agent"
echo "cockpit agent installed"

cargo build --quiet --release --locked -p cockpit-builder
builder="$HOME/Applications/Cockpit Builder.app"
rm -rf "$builder"
mkdir -p "$builder/Contents/MacOS"
cp mac/builder-Info.plist "$builder/Contents/Info.plist"
cp target/release/cockpit-builder "$builder/Contents/MacOS/cockpit-builder"
codesign --force --sign "${identity:--}" "$builder"
echo "Cockpit Builder installed in ~/Applications"
