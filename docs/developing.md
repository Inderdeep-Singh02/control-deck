# Developing Sidelap

```powershell
cargo test
cargo build --release
```

| File | What it does |
| --- | --- |
| `src/main.rs` | Starts everything, tray icon, one copy at a time |
| `src/server.rs` | The web server, phone messages and network rules |
| `src/window.rs`, `src/link.rs` | The window, which is its own process so it only uses memory while open |
| `src/editor.rs`, `src/controls.rs` | The layout editor; the controls, cards and layouts to choose from |
| `src/editor/gallery.rs`, `src/editor/drawing.rs` | Choosing a layout or theme; the phone's page as a picture |
| `src/themes.rs` | The themes as the window draws them. The page has the same ones in its CSS, under `data-theme` |
| `src/grid.rs` | How a page's buttons share the screen. `web/index.html` has the same rules, so change both |
| `src/buttons.rs` | Reads and writes `deck.json` |
| `src/sessions.rs` | The coding sessions on the laptop, from the notes Claude Code and Codex keep |
| `src/usage.rs` | How much of the Claude and Codex limits is used. Never reads their sign-ins |
| `src/networks.rs` | Which networks are approved |
| `src/on_windows`, `src/on_mac` | Everything that is different per system, with the same functions in both |
| &nbsp;&nbsp;`pc.rs`, `sound.rs`, `media.rs` | Keys, mouse, volume, brightness and apps; outputs and mixer; what is playing, and controlling it |
| &nbsp;&nbsp;`listen.rs` | The laptop's sound, for a phone to play. In debug builds `SIDELAP_HEARS=<process>` captures only that one |
| &nbsp;&nbsp;`stats.rs`, `here.rs`, `firewall.rs` | The Stats page's numbers; the networks the laptop is on; letting phones in |
| &nbsp;&nbsp;`host.rs`, `shortcuts.rs` | Starting, quitting and the window; the shortcuts to choose from |
| &nbsp;&nbsp;`open_apps.rs` | Which apps are open, and bringing one to the front |
| &nbsp;&nbsp;`on_mac/private.rs`, `on_mac/layout.rs` | What Apple has no official way for; where letters are on the keyboard |
| `src/update.rs`, `src/news.rs` | Looking for a new version and putting it in place; checking its signature |
| `src/versions.rs` | The window's page about versions |
| `web/index.html`, `web/icons.json` | The phone's page and the icons, built into the program |

`--port` and `--home <folder>` run a second copy for testing, with its own `deck.json` and `data`.
`Sidelap.exe --forget-phones`, run as administrator, removes the firewall rule.

The app was called Control Deck up to version 0.2. Those copies look for updates under the project's old name, which GitHub
still answers as long as no new project takes it, and download `ControlDeck.exe`, so every release has the app under both names.

**On a Mac,** `./build-mac.sh` makes the app in `target/mac`, and `./build-mac.sh universal` makes one for both Apple and
Intel. Without a Mac, start `.github/workflows/mac.yml` by hand under **Actions > Mac app** and GitHub's computers test and
make it. From Windows, `cargo check --target aarch64-apple-darwin --all-targets` at least finds typing mistakes.

## Publishing a version

```powershell
powershell -ExecutionPolicy Bypass -File publish.ps1 0.2.0
```

First say what is new in `docs/whats-new.md`. It becomes the text on the download page, and its list is what people see
under **What's new** in the app's window. Write each point as `- **Title:** text`.

This tests the app, marks the version in git and sends it to GitHub, which builds the Windows app and puts it on the
download page. The script then signs it and announces the version in `update.txt`, which is what every Sidelap reads.

The Mac app is not part of this for now, because GitHub often has no Mac free. `update.txt` then says that there is none,
and Sidelap on a Mac offers no update.

- The repository has to be public: from a private one, nobody can download the update.
- Before it signs, the script asks GitHub which file it built from the version marked on this computer. If the one on the
  download page is another, it stops.
- The signing key is in `.control-deck\signing-key.txt` in the publisher's user folder, never in this project. Keep a copy.
  Without it, installed copies accept no more updates.
