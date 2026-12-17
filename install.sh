#!/bin/sh
# Build mislay and install it for the current user. Run it again to update.
set -e
cd "$(dirname "$0")"
cargo build --release --locked
install -Dm755 target/release/mislay "$HOME/.local/bin/mislay"
mkdir -p "$HOME/.config/systemd/user"
sed "s|/usr/bin/mislay|%h/.local/bin/mislay|" mislay.service > "$HOME/.config/systemd/user/mislay.service"
[ -f "$HOME/.config/mislay/config.toml" ] || install -Dm644 config.example.toml "$HOME/.config/mislay/config.toml"

if [ ! -w /dev/uinput ] || ! id -nG | grep -qw input; then
  echo
  echo "mislay needs access to the keyboard. Run these commands, then log out and back in:"
  echo "  sudo install -Dm644 70-mislay.rules /etc/udev/rules.d/70-mislay.rules"
  echo "  echo uinput | sudo tee /etc/modules-load.d/mislay.conf"
  echo "  sudo usermod -aG input $(id -un)"
  echo "  sudo modprobe uinput && sudo udevadm control --reload && sudo udevadm trigger /dev/uinput"
  echo
fi

systemctl --user daemon-reload
systemctl --user enable mislay.service
systemctl --user restart mislay.service

# The bar widget, on Ryoku desktops only.
if command -v ryoku >/dev/null; then
  ryoku plugin validate "$PWD/plugin"
  if [ -d "$HOME/.local/share/ryoku/plugins/mislay" ]; then ryoku plugin remove mislay; fi
  ryoku plugin add "$PWD/plugin" --bar --yes
fi

# The same for Omarchy.
if command -v omarchy >/dev/null; then
  omarchy plugin validate "$PWD/omarchy"
  dest="$HOME/.config/omarchy/plugins/noname-wq.mislay"
  if [ ! -d "$dest" ]; then
    mkdir -p "$dest"
    cp -r omarchy/. "$dest/"
    omarchy-shell shell reloadPlugins >/dev/null 2>&1 || true
  elif ! diff -rq omarchy "$dest" >/dev/null; then
    cp -r omarchy/. "$dest/"
    omarchy restart shell # it keeps the old code of a widget it has already loaded
  fi
  omarchy bar put noname-wq.mislay --section right || true
fi

echo
"$HOME/.local/bin/mislay" lang list
