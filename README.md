# Control Deck

Turns your phone or tablet into a control deck for this laptop: volume, brightness, media, mic, windows, apps, a sound
page with a volume mixer, live stats, and a trackpad with typing. It needs nothing installed: it opens a web page that
the app serves. Any iPhone, iPad or Android with a browser works, upright or sideways.

This page is about Windows. For a MacBook, read [On a Mac](#on-a-mac) too.

It works on the same Wi-Fi, the phone's hotspot or the USB cable. Nothing goes through the internet.

## Use it

Open `ControlDeck.exe`. The deck is on while the app is open, and off once you quit it.

- Closing the window leaves the deck on. Its icon stays next to the clock: click it to get the window back.
- To turn the deck off, right-click that icon and choose **Quit**.
- To have it always there, turn on **Start with Windows** in the window.

The first time, the window takes you through three things:

1. **Approve** the network you're on.
2. **Allow phones** through Windows Firewall. Windows asks for permission once. The rule covers this program only, on
   port 8766, for devices on the same network.
3. **Scan the code** with your phone or tablet's camera and open the link.

To open the deck like an app, add it to your Home Screen: in Safari tap **Share > Add to Home Screen**, in Chrome on
Android use the menu > **Add to Home screen**. Without the browser's bars there is more room for the deck, too.

If you move `ControlDeck.exe` to another folder, take `deck.json` and the `data` folder with it. It will ask to allow
phones once more.

## Networks

The deck only works on networks you've approved in the app's window. Everywhere else it isn't listening at all, so
it's fine to leave it running when you take the laptop out.

- Approve your home Wi-Fi and your own hotspot. Don't approve networks you share with strangers.
- You approve each network once. Your hotspot may ask once for the cable and once for Wi-Fi.
- If you get a new router, Windows sees a new network, so approve it again.
- To take an approval back, click **Remove** in the window. Phones on that network are cut off immediately.

## App buttons

An app's button opens it. If it is already open, the button brings back the window you used last, also when it was
minimised. A small dot marks the buttons of apps that are open.

Open apps without a button are in the row under the buttons. Tap one to bring it to the front. To give it a button, open
the button picker while the app is open: it lists programs that were never installed too.

## The Sound page

- **Outputs:** tap one to move normal sound and calls there together.
- **Call mode:** one tap moves sound to your headphones, turns the mic on and pauses whatever is playing. Tap again and it puts everything back, except anything you changed by hand during the call.
- **Volume mixer:** a slider for each app with sound open. Tap an app's icon to mute it.

## The Stats page

Processor, memory, graphics cards, disk, network and the ten apps using the most, every 2 seconds.

- The small graphs cover the last minute. Slide a finger along one to read an earlier moment.
- Tap **CPU** or **Memory** to sort the apps.
- The laptop only measures while this tab is on screen.

## Change the buttons

In the window, next to **Buttons**, click **Change**. The phone follows right away.

- Drag a button to move it. Click it to rename or remove it.
- **+** adds an app, a control, a website or a shortcut. For the last two, type it in the search field, such as
  `youtube.com` or `ctrl+shift+t`. The apps you use most come first; that count comes from Windows and stays on the laptop.
- **Layouts** are ready-made sets: Everyday, Most used apps, Music, Calls, Work, Browser and Slides. Your own
  arrangement is kept as **Your earlier buttons**, so you can try them freely.

A new laptop starts with the Everyday layout, made from the apps it has.

### By hand

The buttons are in `deck.json`, next to the app. Change it and save, and the phone updates within a second or two. It
tells you if there is a mistake. Each button has a `label` and exactly one of these:

| Action | Example | What it does |
| --- | --- | --- |
| `app` | `"app": "Chrome"` | Opens an app by its ID, or brings back the window you used last if it is already open |
| `keys` | `"keys": "ctrl+shift+t"` | Presses a shortcut |
| `open` | `"open": "https://youtube.com"` | Opens a website, file or folder |
| `text` | `"text": "Thanks!"` | Types text |
| `do` | `"do": "mic"` | `play`, `next`, `previous`, `mute`, `mic`, `lock` or `call` |

For the other actions, `icon` can be any name in `web/icons.json`.

The `sound` part of the same file sets which output call mode uses, and hides outputs and apps you never need.
Names only have to match the beginning (for outputs, any part) of what Windows shows.

## On a Mac

The same app, made for macOS 12 and later. **It has not run on a real Mac yet**, so expect a few rough edges.

To make it, copy this folder without `data` (that is this laptop's own key) to a Mac that has [Rust](https://rustup.rs)
and run `./build-mac.sh`. The app is then in
`target/mac`. With `./build-mac.sh universal` it works on every Mac, Apple and Intel. Then:

1. Move **Control Deck** to Applications and open it. macOS stops it once, because it doesn't come from a registered
   developer. Go to **System Settings > Privacy & Security**, scroll down and click **Open Anyway**.
2. **Approve** the network you're on.
3. **Let your phone press keys**: the window opens the right list in System Settings, where you turn on Control Deck.
   After an update you may have to remove it from that list and add it again.
4. **Scan the code** with your phone's camera.

Its icon is in the menu bar at the top. Click it to open the window or to quit.

What is different:

- **No volume per app.** macOS has none, so the Sound page shows the main volume and the outputs.
- **App buttons** bring back all windows of an open app, with the one you used last in front.
- **Play/Pause** presses the media key, and macOS picks the player. After pausing, the phone can go on saying "Pause"
  for a while, because many apps keep their sound open.
- **Call mode** moves all sound to your headphones, because a Mac has no separate output for calls.
- **Brightness** is for the MacBook's own screen.
- **Networks** are shown by their router's address, such as "Wi-Fi (192.168.1.1)".
- **The background** is Apple's standard picture if you use one of its moving wallpapers.
- Its files are in `~/Library/Application Support/Control Deck`.

Worth trying first on a real Mac: shortcuts such as Last app and Space left, typing a long text, call mode with Music or
Spotify, and the menu bar icon.

## The look

The background is this laptop's own wallpaper, darkened so text stays readable. It changes when you change your wallpaper
and reopen the deck. If your phone has Reduce Transparency on, the glass becomes solid.

## Good to know

- **Play/Pause works on whatever is playing**, and Play brings back whatever played last. Some YouTube tabs ignore Windows' media commands, so for YouTube the deck presses the page's own button. That needs YouTube in English, and in front in its browser window (other windows can cover it).
- **The phone's screen turns off by itself.** To keep the deck lit, turn that off while you use it. On an iPhone: Settings > Display & Brightness > Auto-Lock > Never.
- **The deck can lock the laptop but not unlock it.** Windows ignores remote keys on the lock screen, and in windows running as administrator.
- **Anyone with your deck link on an approved network can control the laptop.** For a new link, quit the app, delete `data\key.txt`, open the app and scan the new code.
- The connection is not encrypted, which is why networks need approval. In public, use your hotspot or the cable.
- If you open the deck on your phone on a shared Wi-Fi, someone there could still see the link. It won't work for them there, but make a new link if you're worried.
- If something goes wrong, look in `data\log.txt`. It never contains what you type.

## For developers

```powershell
cargo test
cargo build --release
```

| File | What it does |
| --- | --- |
| `src/main.rs` | Starts everything, tray icon, one copy at a time |
| `src/server.rs` | The web server, phone messages and network rules |
| `src/window.rs`, `src/link.rs` | The window, which is its own process so it only uses memory while open |
| `src/picker.rs`, `src/controls.rs` | Changing the buttons; the controls and layouts to choose from |
| `src/buttons.rs` | Reads and writes `deck.json` |
| `src/networks.rs` | Which networks are approved |
| `src/on_windows`, `src/on_mac` | Everything that is different per system, with the same functions in both |
| &nbsp;&nbsp;`pc.rs`, `sound.rs`, `media.rs` | Keys, mouse, volume, brightness and apps; outputs and mixer; play, pause and skip |
| &nbsp;&nbsp;`stats.rs`, `here.rs`, `firewall.rs` | The Stats page's numbers; the networks the laptop is on; letting phones in |
| &nbsp;&nbsp;`host.rs`, `shortcuts.rs` | Starting, quitting and the window; the shortcuts to choose from |
| &nbsp;&nbsp;`open_apps.rs` | Which apps are open, and bringing one to the front |
| &nbsp;&nbsp;`on_mac/private.rs`, `on_mac/layout.rs` | What Apple has no official way for; where letters are on the keyboard |
| `web/index.html`, `web/icons.json` | The phone's page and the icons, built into the program |

`--port` and `--home <folder>` run a second copy for testing, with its own `deck.json` and `data`.
`ControlDeck.exe --forget-phones`, run as administrator, removes the firewall rule.

`.github/workflows/mac.yml` tests and makes the Mac app on GitHub's computers, for when there is no Mac around. It only
runs when started by hand. From Windows, `cargo check --target aarch64-apple-darwin --all-targets` at least finds typing
mistakes in the Mac parts.
