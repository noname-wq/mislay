.pragma library

// Panel texts. To add a translation, copy one block under your language code
// and list the code in `order`.
var order = ["en", "uk"];

var all = {
    en: {
        name: "English",
        running: "Running", stopped: "Not running", paused: "Paused, manual only", excluded: "Off in this window",
        pause: "Pause", resume: "Resume", start: "Start the service: systemctl --user enable --now mislay",
        auto: "Switch layout", autoHint: "fixes the word after a space",
        shortWords: "Short words before it", shortHint: "fixes the start of the sentence too",
        typos: "Fix typos", typosHint: "todya → today",
        caution: "Caution", low: "low", normal: "normal", high: "high",
        hotkey: "Hotkey", hotkeyHint: "last word, with Shift: selection",
        rightctrl: "right Ctrl", leftctrl: "left Ctrl", rightmeta: "right Super",
        languages: "Languages", needed: "Needed for your layouts:", mb: "MB",
        download: "Download", downloading: "downloading…", building: "preparing…", failed: "Could not install: ",
        unsupported: "manual only", uiLanguage: "Panel language", system: "system",
        recent: "Recent corrections", never: "leave alone",
        exceptions: "Words left alone: "
    },
    uk: {
        name: "Українська",
        running: "Працює", stopped: "Не запущено", paused: "Пауза, лише вручну", excluded: "Вимкнено в цьому вікні",
        pause: "Пауза", resume: "Продовжити", start: "Запустіть сервіс: systemctl --user enable --now mislay",
        auto: "Автоперемикання", autoHint: "ghbdsn → привіт після пробілу",
        shortWords: "Короткі слова перед ним", shortHint: "z yt pyf. → я не знаю",
        typos: "Виправлення помилок", typosHint: "декулька → декілька",
        caution: "Обережність", low: "низька", normal: "звичайна", high: "висока",
        hotkey: "Гаряча клавіша", hotkeyHint: "слово, з Shift — виділене",
        rightctrl: "правий Ctrl", leftctrl: "лівий Ctrl", rightmeta: "правий Super",
        languages: "Мови", needed: "Потрібні для ваших розкладок:", mb: "МБ",
        download: "Завантажити", downloading: "завантаження…", building: "підготовка…", failed: "Не вдалося встановити: ",
        unsupported: "лише вручну", uiLanguage: "Мова панелі", system: "системна",
        recent: "Останні виправлення", never: "не чіпати",
        exceptions: "Слів-винятків: "
    }
};

function pick(setting, locale) {
    if (all[setting])
        return all[setting];
    return all[String(locale).split("_")[0]] || all.en;
}
