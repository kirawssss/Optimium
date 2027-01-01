# Optimium

A lightweight web browser for Windows, written in Rust. The interface is native (Direct2D), and pages are rendered by WebView2, the engine already included in Windows 11.

- Unpacked Chrome extensions: drop them into `data/extensions`
- Built-in ad blocker (EasyList, EasyPrivacy, Liste FR)
- Tear-off tabs, history, favorites, session restore
- Inactive tabs go to sleep
- Automatic updates
- 31 interface languages, picked from your Windows settings
- Theme, accent color, search engine and more in `data/settings.json`

## Install

Download `Optimium.exe` from the [latest release](https://github.com/kirawssss/Optimium/releases/latest) and put it in its own folder. Your data is stored next to it, in `data`.

## Languages

Optimium follows the Windows display language and falls back to English. To force one, set `"language"` in `settings.json`, for example `"de"` or `"pt-BR"`.

All texts are in [`res/languages.txt`](res/languages.txt), one block per language. Corrections are welcome.

## Build

```
cargo build --release
```

## Known limitations

- Extensions that rely on `chrome.userScripts` (Tampermonkey) or on a side panel do not fully work.
- Extensions see each tab as a separate window.
