# mislay

**Typed in the wrong layout? Fixed before you notice.**

Automatic keyboard layout and typo correction for [Hyprland](https://hyprland.org). Written in Rust, works offline.

[Українською](README.uk.md)

```
ghbdsn         →  привіт
z yt pyf.      →  я не знаю
руддщ          →  hello
kalhm;era      →  καλημέρα
todya          →  today
```

## What it does

- **Switches the layout for you.** When you press space after a word that makes no sense in the current layout but does in another, mislay retypes it and switches. Short words before it in the same sentence are fixed too.
- **Fixes typos**, but only when one common word is clearly what you meant. Slang, names and code are left alone as far as possible.
- **Keeps up with fast typing.** Keys pressed during a correction wait a fraction of a second and arrive in order.
- **Learns from undo.** Tap right Ctrl right after a correction to undo it; that word is left alone from then on.
- **Works with any XKB layout**, including dead keys and AltGr letters, and with more than two layouts.

Tapping right Ctrl at any other time converts the last word. Shift + right Ctrl converts the selected text.

## Languages

| | Layout switching | Typos |
|---|---|---|
| English, Ukrainian, Bulgarian, Greek | yes | yes |
| German | where the keys differ (y/z, umlauts) | yes |
| Polish | not needed next to English: same keys | yes |

Languages are downloaded when you ask, not bundled:

```sh
mislay lang list
mislay lang add en uk
```

Files come from pinned versions of the [LibreOffice dictionaries](https://github.com/LibreOffice/dictionaries) and [FrequencyWords](https://github.com/hermitdave/FrequencyWords), are checked against known SHA-256 sums, and are turned into a compact dictionary on your machine. Other layouts still get the manual hotkey.

**Adding a language:** add an entry to [`languages.json`](languages.json), then run `mislay lang add xx` and `mislay lang test xx`, and include the numbers in your pull request.

## Install

Needs Hyprland, Rust, `libxkbcommon`, `curl`, and `wl-clipboard` and `wtype` for converting selections.

```sh
git clone https://github.com/noname-wq/mislay
cd mislay
./install.sh
mislay lang add en uk   # your languages
mislay check
```

mislay reads the keyboard through `/dev/input` and types through `/dev/uinput`, so your user must be in the `input` group. The installer prints the exact commands if something is missing.

On a [Ryoku](plugin/README.md) desktop the installer also adds a bar widget with a settings panel; on [Omarchy](omarchy/) it adds a bar icon with settings and recent corrections.

## Settings

`~/.config/mislay/config.toml`; see [`config.example.toml`](config.example.toml). Common switches:

```sh
mislay ctl toggle            # pause or resume, handy as a Hyprland bind
mislay ctl pause 15          # pause for 15 minutes
mislay ctl app off           # no automatic corrections in the current program
mislay ctl set caution high  # low, normal, high
mislay ctl set spellcheck false
```

Automatic corrections are off in terminals and code editors by default. Password managers are ignored completely.

## Privacy

A program that reads your keyboard deserves suspicion, so here is all of it:

- Keys are kept in memory only (at most 256) and forgotten at Enter, a click or tap, or a window change.
- The last 10 corrections are kept in memory for the panel. Turn this off with `history = false`.
- Written to disk: your settings, and words whose correction you undid (`~/.local/state/mislay/`).
- The only network access is downloading languages when you ask.
- Membership in the `input` group lets *any* program you run read the keyboard, not only mislay. Decide whether that is acceptable to you.

mislay cannot recognise a password field in a web page. What you type there is treated like any other text until you press Enter, so add such windows to `exclude_classes` or pause mislay if that worries you.

## Limitations

- Hyprland only for now.
- Chinese, Japanese and Korean use input methods and are not supported.
- Typo correction sometimes guesses wrong. Set `caution` to `high` or turn it off.

## Licence

[MIT](LICENSE). Downloaded dictionaries and word lists keep their own licences.
