# Optimium

A lightweight web browser for Windows, written in Rust. The interface is native (Direct2D), and pages are rendered by WebView2, the engine already included in Windows 11.

- Saved passwords and form filling, sign-in to Google and other sites that lasts between sessions
- Private windows that leave nothing behind, with strict tracking protection
- Built-in ad blocker (EasyList, EasyPrivacy, Liste FR)
- Pinned tabs, tear-off tabs, muted tabs, and sleeping inactive tabs
- History, favorites (with import from Brave, Chrome, Edge, Opera and Vivaldi), frequent sites, session restore
- Downloads, find in page, printing, PDF, zoom remembered per site
- Unpacked Chrome extensions: drop them into `data/extensions`
- Site shortcuts in the address bar: `!yt`, `!w`, `!gh`, `!m` and more
- Automatic updates, and recovery when a page or the engine crashes
- 31 interface languages, themes and accent color

## Install

Download `Optimium.exe` from the [latest release](https://github.com/kirawssss/Optimium/releases/latest) and put it in its own folder. Your data is stored next to it, in `data`.

## Languages

Optimium follows the Windows display language and falls back to English. You can choose another one in Settings.

All texts are in [`res/languages.txt`](res/languages.txt), one block per language. Corrections are welcome.

## Build

```
cargo build --release
```

## Known limitations

- Extensions that rely on `chrome.userScripts` (Tampermonkey) or on a side panel do not fully work.
- Extensions see each tab as a separate window.
- Private windows do not run extensions.
- Passwords are stored by WebView2, encrypted with your Windows account. They cannot be listed one by one, imported from another browser, or synced.
