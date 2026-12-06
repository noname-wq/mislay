# mislay for the Ryoku bar

Bar widget for [mislay](https://github.com/noname-wq/mislay), automatic keyboard layout and typo correction.

- **On the bar:** the current layout and a status dot: bright when running, dim when paused, red when the service is not running. An arrow means a language still has to be downloaded.
- **In the panel:** pause, language downloads, switches for each kind of correction, caution, hotkey, panel language, and the last five corrections with a "leave alone" button.

## What it runs, reads and writes

- Runs only `mislay ctl watch` (state) and `mislay ctl …` (commands from the panel). The `mislay` program is installed separately and runs as a user service.
- The widget writes nothing itself. mislay keeps panel settings in `~/.local/state/mislay/`.
- The widget makes no network requests. When you press **Download**, mislay fetches the listed languages from `raw.githubusercontent.com`.
- No administrator rights.

Translations live in `service/strings.js`.
