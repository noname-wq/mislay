# mislay for the Omarchy bar

Bar widget for [mislay](https://github.com/noname-wq/mislay), automatic keyboard layout and typo correction. `./install.sh` in the main folder installs it.

- **On the bar:** a keyboard, crossed out and dim while paused, in the urgent colour when the service is not running or a language is missing. Right click pauses and resumes.
- **On click:** a panel with the kinds of correction, caution, a switch for the program you are in, a 15 minute pause, the words left alone, and the last five corrections.
- **From the keyboard:** arrows or `hjkl` move and change, Enter activates, `x` on a correction leaves that word alone and on a word left alone forgets it, Esc closes.

To open the panel with a key, add this to `~/.config/hypr/bindings.lua`:

```lua
o.bind("SUPER + CTRL + M", "mislay", { panel = "noname-wq.mislay" })
```

It runs `mislay ctl …` and, when you switch on a stopped service, `systemctl --user start mislay.service`. It writes no files and uses no network.

Strings are in `i18n/`, one file per Omarchy language code; a missing language falls back to English.
