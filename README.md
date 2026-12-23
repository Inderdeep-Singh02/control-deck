<img src="assets/icon_256.png" width="88" align="right" alt="">

# Control Deck

Your phone or tablet as a control deck for your laptop. Tap a button to pause the music, bring an app forward, mute the
mic or lock the screen.

![The Control Deck window on the laptop, with the Deck and Sound pages on two phones](docs/hero.webp)

- **Nothing to install on the phone.** Scan a code and the deck opens in the browser. Any iPhone, iPad or Android works.
- **Your own buttons:** apps, shortcuts, websites, media keys and more.
- **Private:** it works over your own Wi-Fi, your phone's hotspot or the USB cable, never through the internet.
- **Light:** it uses next to nothing while it waits next to the clock.

**[Download for Windows or Mac](https://github.com/Inderdeep-Singh02/control-deck/releases/latest)**

The Mac version is written but has not run on a real Mac yet. Read [On a Mac](#on-a-mac) first.

## What's on it

![The four pages: Deck, Sound, Stats and Trackpad](docs/pages.webp)

| Page | What it does |
| --- | --- |
| **Deck** | Volume, brightness and your buttons. The row below shows other open apps: tap one to bring it to the front. |
| **Sound** | Switch between headphones and speakers, set each app's volume, and get ready for a call with one tap. |
| **Stats** | Processor, memory, graphics, disk, network and the busiest apps, live. |
| **Trackpad** | Move the mouse, scroll, drag and type from your phone. |

It fits every screen, upright or sideways, from small phones to tablets.

![The deck on a tablet and on a phone held sideways](docs/devices.webp)

## Start

Open `ControlDeck.exe`. Windows may say that it doesn't know the publisher: click **More info > Run anyway**. The window
then takes you through three things:

1. **Approve** the network you're on.
2. **Allow phones** through Windows Firewall. Windows asks for permission once. The rule covers this program only, on
   port 8766, for devices on the same network.
3. **Scan the code** with your phone or tablet's camera and open the link.

To open the deck like an app, add it to your Home Screen: in Safari tap **Share > Add to Home Screen**, in Chrome on
Android use the menu > **Add to Home screen**. Without the browser's bars there is more room for the deck, too.

![Pairing a phone, changing the buttons, and an update](docs/window.webp)

- The deck is on while the app is open. Closing the window leaves it on: its icon stays next to the clock.
- To turn it off, right-click that icon and choose **Quit**.
- To have it always there, turn on **Start with Windows**.
- Its settings are next to the program, in `deck.json` and the `data` folder. If you move it, take those along.

## Updates

When a new version is out, the window says so. Click **Update** and Control Deck downloads it, replaces itself and opens
again. Your buttons and your phone's link stay as they are.

It asks GitHub for the newest version twice a day and sends nothing about you or your laptop. Every update carries a
signature, and the app refuses one that doesn't come from the publisher. To turn this off, put `"updates": false` in
`deck.json`.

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

1. Open `Control-Deck.zip`, move **Control Deck** to Applications and open it. macOS stops it once, because it doesn't
   come from a registered developer. Go to **System Settings > Privacy & Security**, scroll down and click **Open
   Anyway**.
2. **Approve** the network you're on.
3. **Let your phone press keys**: the window opens the right list in System Settings, where you turn on Control Deck.
   After an update, remove it from that list and turn it on again if your phone's buttons stop working.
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

The background is your laptop's own wallpaper, darkened so text stays readable. It changes when you change your wallpaper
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
| `src/update.rs`, `src/news.rs` | Looking for a new version and putting it in place; checking its signature |
| `web/index.html`, `web/icons.json` | The phone's page and the icons, built into the program |

`--port` and `--home <folder>` run a second copy for testing, with its own `deck.json` and `data`.
`ControlDeck.exe --forget-phones`, run as administrator, removes the firewall rule.

**On a Mac,** `./build-mac.sh` makes the app in `target/mac`, and `./build-mac.sh universal` makes one for both Apple and
Intel. Without a Mac, start `.github/workflows/mac.yml` by hand under **Actions > Mac app** and GitHub's computers test and
make it. From Windows, `cargo check --target aarch64-apple-darwin --all-targets` at least finds typing mistakes.

### Publishing a version

```powershell
powershell -ExecutionPolicy Bypass -File publish.ps1 0.2.0
```

This tests the app, marks the version in git and sends it to GitHub, which builds both apps and puts them on the download
page. The script then signs them and announces the version in `update.txt`, which is what every Control Deck reads.

- The repository has to be public: from a private one, nobody can download the update.
- The signing key is in `.control-deck\signing-key.txt` in the publisher's user folder, never in this project. Keep a copy.
  Without it, installed copies accept no more updates.
