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

## Keyboard

Everything can be done without the mouse, in both modes. Press `F1` to see every shortcut.

| Keys | Action |
| --- | --- |
| `Ctrl+L`, then `Tab` / `Shift+Tab` or arrows | Go through suggestions, open tabs and commands |
| Type a command name ("history", "settings"...) then `Tab`, `Enter` | Run it |
| `Alt+Enter` | Open the address in a new tab |
| `Ctrl+Enter` | Complete a name: `wikipedia` becomes `www.wikipedia.com` |
| `Shift+Delete` | Remove the selected suggestion from history |
| `Ctrl+L`, `Tab`, `Enter` (classic) or `Ctrl+T`, `Tab`, `Enter` (future) | Back to the previous page you viewed |
| `F8` or `Alt+G` | Show a letter on every link, button and field: type it to open, with `Shift` for a new tab. Letters stay from page to page until you press `F8` again |
| `Ctrl+Tab` | Back to the last page you viewed. Keep `Ctrl` held to choose in the list (can be turned off in Settings) |
| `Ctrl+PgUp` / `Ctrl+PgDn` | Previous or next tab, in tab order |
| `Ctrl+Shift+A` | Search open tabs. `Delete` closes the selected one |
| `Ctrl+Shift+L` | Copy the page address |
| `yt`, `gh`, `ddg`... then `Tab` | Search on that site |
| `Ctrl+Z` in History and Favorites | Bring back the last deleted line |
| Arrows, `Enter`, `Delete` in All pages, History, Favorites and Settings | Choose, open or change, close or remove |
| `Ctrl+Shift+D` (future mode) | Two pages side by side |
| `Ctrl+M`, `Ctrl+,`, `Ctrl+Shift+PgUp/PgDn`, `F6` | Mute, settings, move the tab, address bar and back |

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
