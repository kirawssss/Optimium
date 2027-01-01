# Optimium

A lightweight web browser for Windows, written in Rust. The interface is native (Direct2D), and pages are rendered by WebView2, the engine already included in Windows 11.

- Two interfaces, switchable at any time in Settings:
  - **Classic mode**: tabs and a toolbar
  - **Future mode**: no tabs, no toolbar. The page fills the whole window, and one capsule slides in when you reach the top
- Saved passwords and form filling, sign-in to Google and other sites that lasts between sessions
- Private windows that leave nothing behind, with strict tracking protection
- Built-in ad blocker (EasyList, EasyPrivacy, Liste FR)
- Pinned tabs, tear-off tabs, muted tabs, and sleeping inactive tabs
- History, favorites, frequent sites, session restore
- Import from Brave, Chrome, Edge, Opera and Vivaldi: favorites, history, extensions, search engine, zoom levels and settings. Passwords are imported from the CSV file your browser exports
- Downloads, find in page, printing, PDF, zoom remembered per site
- Unpacked Chrome extensions: drop them into `data/extensions`
- Site shortcuts in the address bar: `!yt`, `!w`, `!gh`, `!m` and more
- Updates downloaded and checked in the background, installed only when you agree
- Recovery when a page or the engine crashes
- 31 interface languages, themes and accent color

## Install

Download `Optimium.exe` from the [latest release](https://github.com/kirawssss/Optimium/releases/latest) and put it in its own folder. Your data is stored next to it, in `data`.

## Future mode

- **Click** the capsule to search, type an address or run a command. **Hover** it for back, forward, reload, favorites and extensions.
- **Pull it straight down** to see the previous page behind, and release to go back to it.
- **Pull it down and sideways** to put two pages side by side. Drag the divider to resize them, click it to separate them.
- **Pull it to the bottom**, or press `Ctrl+T`, to see all your pages.

All the usual keyboard shortcuts work in both modes.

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
- Passwords are stored by WebView2, encrypted with your Windows account. They cannot be listed one by one or synced.
- Open sign-ins (cookies) and extension data are not imported: browsers protect them. Sign in again once on each site.
