#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
user="${COCKPIT_USER:-mobile}"
port="${COCKPIT_PORT:-2222}"
./ios/package.sh
iproxy "$port:22" >/dev/null 2>&1 &
tunnel=$!
control=$(mktemp -d)/ssh
trap 'ssh -O exit -o ControlPath="$control" localhost 2>/dev/null || true; kill "$tunnel"' EXIT
sleep 1
ssh -M -f -N -o ControlPath="$control" -p "$port" "$user@localhost"
tar -C target -czf target/Cockpit.tgz Cockpit.app cockpitd dev.catanna.cockpitd.plist
scp -O -o ControlPath="$control" -P "$port" target/Cockpit.tgz "$user@localhost:/var/mobile/Cockpit.tgz"
ssh -t -o ControlPath="$control" -p "$port" "$user@localhost" 'export PATH=/var/jb/usr/bin:/var/jb/usr/sbin:/var/jb/bin:$PATH
as_root=sudo; [ "$(id -u)" = 0 ] && as_root=
$as_root rm -rf /var/jb/Applications/Cockpit.app &&
stage=$(mktemp -d /var/mobile/cockpit.XXXXXX) &&
tar -C "$stage" -xzf /var/mobile/Cockpit.tgz &&
$as_root chown -R root:wheel "$stage/Cockpit.app" "$stage/cockpitd" "$stage/dev.catanna.cockpitd.plist" &&
$as_root chmod 644 "$stage/dev.catanna.cockpitd.plist" &&
$as_root mkdir -p /var/jb/usr/libexec /var/jb/Library/LaunchDaemons &&
$as_root mv "$stage/Cockpit.app" /var/jb/Applications/ &&
$as_root mv -f "$stage/cockpitd" /var/jb/usr/libexec/cockpitd &&
$as_root mv -f "$stage/dev.catanna.cockpitd.plist" /var/jb/Library/LaunchDaemons/ &&
rmdir "$stage" &&
rm /var/mobile/Cockpit.tgz &&
{ $as_root launchctl bootout system/dev.catanna.cockpitd 2>/dev/null; sleep 1; true; } &&
$as_root launchctl bootstrap system /var/jb/Library/LaunchDaemons/dev.catanna.cockpitd.plist &&
uicache -p /var/jb/Applications/Cockpit.app &&
echo Cockpit installed'
