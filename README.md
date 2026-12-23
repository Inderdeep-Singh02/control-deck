# Control Deck

Turns your phone or tablet into a control deck for this laptop: volume, brightness, media, mic, windows, apps, a sound
page with a volume mixer, live stats, and a trackpad with typing. It needs nothing installed: it opens a web page that
the app serves. Any iPhone, iPad or Android with a browser works, upright or sideways.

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
| `app` | `"app": "Chrome"` | Opens an app by its ID, with its own icon |
| `keys` | `"keys": "ctrl+shift+t"` | Presses a shortcut |
| `open` | `"open": "https://youtube.com"` | Opens a website, file or folder |
| `text` | `"text": "Thanks!"` | Types text |
| `do` | `"do": "mic"` | `play`, `next`, `previous`, `mute`, `mic`, `lock` or `call` |

For the other actions, `icon` can be any name in `web/icons.json`.

The `sound` part of the same file sets which output call mode uses, and hides outputs and apps you never need.
Names only have to match the beginning (for outputs, any part) of what Windows shows.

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
| `src/media.rs`, `src/youtube.rs` | Play, pause and skip |
| `src/sound.rs`, `src/pc.rs` | Outputs and mixer; keys, mouse, volume, brightness, apps |
| `src/stats.rs` | The Stats page's numbers |
| `src/networks.rs`, `src/firewall.rs` | Where the deck may be used |
| `web/index.html`, `web/icons.json` | The phone's page and the icons, built into the program |

`--port` and `--home <folder>` run a second copy for testing, with its own `deck.json` and `data`.
`ControlDeck.exe --forget-phones`, run as administrator, removes the firewall rule.
