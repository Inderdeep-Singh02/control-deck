<img src="assets/icon_256.png" width="88" align="right" alt="">

# Sidelap

Your phone or tablet as a control panel for your laptop. Skip a song, bring an app forward, mute the mic, or see which
coding session is waiting for you.

![The Sidelap window on the laptop, with two pages of the deck on two phones](docs/hero.webp)

- **Nothing to install on the phone.** Scan a code and the deck opens in the browser. Any iPhone, iPad or Android works.
- **Ready in one click:** pick a layout for everyday use, music, calls, office work or coding, or make your own.
- **Six looks:** glass over your wallpaper, or one of five themes.
- **Private:** it works over your own Wi-Fi, your phone's hotspot or the USB cable, never through the internet.
- **Light:** it uses next to nothing while it waits next to the clock.

**[Download for Windows](https://github.com/Inderdeep-Singh02/sidelap/releases/latest)**

A Mac version is on its way. See [On a Mac](#on-a-mac).

## What's on it

![The five pages: Deck, Sound, Sessions, Stats and Trackpad](docs/pages.webp)

| Page | What it does |
| --- | --- |
| **Deck** | Your buttons and cards. Swipe for more pages. The row below shows other open apps: tap one to bring it to the front. |
| **Sound** | What's playing, headphones or speakers, or your phone instead, each app's volume and output, ready for a call with one tap, and your videos. |
| **Sessions** | Which Claude Code and Codex sessions wait for you, work or are done. Answer them right there. How much of your limits is used, too. |
| **Stats** | Processor, memory, graphics, disk, network and the busiest apps, live. |
| **Trackpad** | Move the mouse, scroll, drag and type from your phone. |

It fits every screen, upright or sideways, from small phones to tablets.

![The deck on a tablet and on a phone held sideways](docs/devices.webp)

## Themes

![The deck in six themes: Glass, Midnight, Paper, Terminal, Keyboard and Dusk](docs/themes.webp)

In the window, click the name next to **Theme** and pick one. Your phone changes right away.

## Start

Open `Sidelap.exe`. Windows may say that it doesn't know the publisher: click **More info > Run anyway**. The window
then takes you through three things:

1. **Approve** the network you're on.
2. **Allow phones** through Windows Firewall. Windows asks for permission once. The rule covers this program only, on
   port 8766, for devices on the same network.
3. **Scan the code** with your phone or tablet's camera and open the link.

To open the deck like an app, add it to your Home Screen: in Safari tap **Share > Add to Home Screen**, in Chrome on
Android use the menu > **Add to Home screen**. Without the browser's bars there is more room for the deck, too.

![Pairing a phone and changing the layout](docs/window.webp)

- The deck is on while the app is open. Closing the window leaves it on: its icon stays next to the clock.
- To turn it off, right-click that icon and choose **Quit**.
- To have it always there, turn on **Start with Windows**.
- Its settings are next to the program, in `deck.json` and the `data` folder. If you move it, take those along.

## Updates

When a new version is out, the window says so. Click **Update** and Sidelap downloads it, replaces itself and opens
again. Your buttons and your phone's link stay as they are.

The last line of the window says which version you have. **Check for updates** looks for a newer one and shows what's new.

It asks GitHub for the newest version when you open the window and every few hours, and sends nothing about you or your
laptop. Every update carries a signature, and the app refuses one that doesn't come from the publisher. To stop
it from looking by itself, put `"updates": false` in `deck.json`.

## Networks

The deck only works on networks you've approved in the app's window. Everywhere else it isn't listening at all, so
it's fine to leave it running when you take the laptop out.

- Approve your home Wi-Fi and your own hotspot. Don't approve networks you share with strangers.
- You approve each network once. Your hotspot may ask once for the cable and once for Wi-Fi.
- If you get a new router, Windows sees a new network, so approve it again.
- To take an approval back, click **Remove** next to the network. If you approved several, the arrow next to it shows them all.
  Phones on that network are cut off immediately.

## App buttons

An app's button opens it. If it is already open, the button brings back the window you used last, also when it was
minimised. A small dot marks the buttons of apps that are open.

Open apps without a button are in the row under the buttons. Tap one to bring it to the front. To give it a button, open
the layout editor while the app is open: it lists programs that were never installed too.

## Music

Whatever plays on the laptop shows its cover, title and artist on the Sound page, and on the Deck if you put it there.

- Skip, go back, shuffle, repeat, or slide to another moment, as far as the player allows it.
- If several things play, such as Spotify and a video, tap a name to choose which one you control.

## Watch here

- **YouTube:** with a video in the front tab of Chrome, Edge or Brave, the player has a phone button. The video pauses on the
  laptop and goes on where you are, from the same second. **Back to the laptop** does the reverse. An iPhone may want one
  more tap on the video first. A few videos only play on YouTube itself, and then there is a button for that.
- **Your own videos:** **Videos** on the Sound page lists the newest ones in the laptop's Videos, Downloads and Desktop
  folders. Most MP4 and MOV files play everywhere. For others it depends on the phone.

## Coding sessions

The **Sessions** page is there if you use Claude Code (in its app or a terminal) or Codex on the laptop. Each session has
one card, and those that wait for you come first. The number on the tab says how many. Tap a card for what is in it:

- **It asks something:** the question, to answer right there. If several sessions ask, one is open and the others show their
  question in short. Answer one and the next opens.
- **Your turn:** what Claude said last, its summary and question with their buttons, and a field for your reply.
- **Open on the laptop** shows the session there: in the Claude app the session itself, otherwise its terminal.

![A session that asks for permission, and a finished one to reply to](docs/sessions.webp)

| It says | What that means |
| --- | --- |
| **Has a question**, **Needs your permission** | It can't go on without you. |
| **Working** | It is busy. |
| **Still running something** | It stopped writing, but a command it started is still going, such as a build. |
| **Another session here is working** | It has nothing to do itself, but another session in the same folder does. |
| **Your turn** | It finished and nothing is running. It can't tell whether the whole job is done. |

Codex doesn't say when it is waiting, so its sessions are only working or your turn.

### Your limits

At the top of the page: how much of your Claude and Codex limits you have used, and when they start again. The bar turns amber
at 80%.

- **Claude:** Sidelap asks Claude Code itself, which has to be signed in on the laptop once, also if you only use the Claude
  app. If it isn't, tap the line that says so and the sign-in opens on the laptop. Sidelap never sees or reads it.
- **Codex:** the numbers come from its last session, so they are as old as that.
- The laptop only looks while this page or the **AI usage** card is on screen.

### Answering

What Claude Code or Codex asks shows up on the deck as well:

- **A permission:** the whole command or change, with Allow and Deny. Allow counts for this one time.
- **A question** (Claude Code): its options, or your own words.
- **A plan** (Claude Code): go ahead, or say what should change.

| | Claude Code | Codex |
| --- | --- | --- |
| **Who is asked** | Phone and laptop at the same time. The first answer counts. | Your phone first. After a minute, or without a phone, the laptop. |
| **To start** | Nothing. | Trust Sidelap's hook once: type `/hooks` in Codex. |

If something doesn't fit on the screen, scroll through all of it before you can allow it. What is too long to read on a phone
can only be allowed on the laptop.

For this, Sidelap adds one hook to Claude Code's `settings.json` and one to Codex's `hooks.json` when a phone first connects,
and changes nothing else in them. When Sidelap closes it takes them out again, and both ask on the laptop as usual. If you
don't want this at all, put `"answers": false` in `deck.json`.

Cursor, Copilot and Gemini CLI offer no way to answer them from another app just when they ask, so they stay on the
laptop.

### Replying

Your reply goes to Claude Code as if you had typed it on the laptop. This works on Windows, for sessions in the Claude app and
in a terminal, and only while it is your turn. A session that works or asks for permission takes no reply, so a stray
"yes" can't allow anything.

- **In the Claude app**, the session opens on the laptop first. If there is unsent text in it, or several sessions are side
  by side, Sidelap leaves it alone and says so.
- **In a terminal**, no window has to be open or in front. Text you left unsent there goes along with your reply.
- **Codex** and Claude Code inside an editor can't take replies from the deck.

## The Sound page

- **Outputs:** tap one to move normal sound and calls there together.
- **This phone** (Windows): what the laptop plays comes out of your phone or tablet, or its headphones, and the laptop is quiet.
  Volume and mute are then the phone's own. Keep the page open. Tap it again, or another output, to go back. If the phone
  drops out, the laptop pauses what plays, so it isn't suddenly loud there. It comes a moment later than on the laptop,
  which you may notice with a video.
- **Call mode:** one tap moves sound to your headphones, turns the mic on and pauses whatever is playing. Tap again and it puts everything back, except anything you changed by hand during the call.
- **Volume mixer:** a slider for each app with sound open. Tap an app's icon to mute it.
- **An output per app** (Windows): the small speaker next to an app gives it one of its own, such as music on the speakers and
  everything else on your headphones. Windows remembers it. Some apps only move when they start playing again.

## The Stats page

Processor, memory, graphics cards, disk, network and the ten apps using the most, every 2 seconds.

- The small graphs cover the last minute. Slide a finger along one to read an earlier moment.
- Tap **CPU** or **Memory** to sort the apps.
- The laptop only measures while this page or one of its cards is on screen.

## Choose a layout

In the window, next to **Layout**, click **Choose**. Each layout is shown as it will look on your phone, with your own apps.
Click one to see all its pages, then **Use this layout**.

| For everyone | |
| --- | --- |
| **Everyday** | What's playing, quick controls and your most used apps. A new laptop starts with this one. |
| **Simple** | Eight big buttons. |
| **Music and films** | A big player for the sofa. |
| **Calls and slides** | Mute with one tap, and a second page for your slides. |
| **Office** | Copy, paste and windows side by side. |

| For people who code | |
| --- | --- |
| **Coding** | Sessions that wait for you, your tools, and VS Code shortcuts. |
| **AI assistants** | Say yes, stop, or send a ready-made prompt to Claude Code or Codex. |
| **Laptop at a glance** | Live numbers. |
| **Full desk** | Four pages with all of it. |

A layout you made yourself is kept: **Back to my own** brings it back.

## Change the layout

Next to **Layout**, click **Edit**. You see your phone's screen, and your phone follows right away.

- **Move:** drag a button. Drop it on another page's name to move it there.
- **Resize:** drag its corner. Anything can be up to 4 wide and 4 high.
- **Add:** drag from the list, or click. There are apps, controls and cards: what's playing, coding sessions, a clock,
  sliders and live numbers. For a website or shortcut, type it in the search field, such as `youtube.com` or `ctrl+shift+t`.
- **Pages:** **+** next to the names adds one.
- **Open a page with an app:** choose the app under the page's name, and the deck turns to that page whenever you use the app on
  the laptop, and back when you leave it. An empty page is filled with buttons that suit the app.

Which apps you use most comes from Windows and stays on the laptop.

### By hand

The layout is in `deck.json`, next to the app. Change it and save, and the phone updates within a second or two. It
tells you if there is a mistake. With one page it is a list of `buttons`, with more a list of `pages`, each with a `name`
and its own `buttons`, and `"apps": ["Chrome"]` if it should open with an app. Each button has a `label`, a `"size": "2x1"` if it is larger than one place, and exactly one of these:

| Action | Example | What it does |
| --- | --- | --- |
| `app` | `"app": "Chrome"` | Opens an app by its ID, or brings back the window you used last if it is already open |
| `keys` | `"keys": "ctrl+shift+t"` | Presses a shortcut. On Windows, `num0` to `num9` are the keys of the number block |
| `open` | `"open": "https://youtube.com"` | Opens a website, file or folder |
| `text` | `"text": "Thanks!"` | Types text |
| `do` | `"do": "mic"` | `play`, `next`, `previous`, `mute`, `mic`, `lock` or `call` |
| `card` | `"card": "music"` | `music`, `sessions`, `usage`, `volume`, `brightness`, `clock`, `processor`, `memory`, `graphics`, `disk`, `network` or `space` |

For the other actions, `icon` can be any name in `web/icons.json`. A `theme` next to the pages is one of `glass`, `midnight`, `paper`,
`terminal`, `keyboard` or `dusk`.

The `sound` part of the same file sets which output call mode uses, and hides outputs and apps you never need.
Names only have to match the beginning (for outputs, any part) of what Windows shows.

## On a Mac

The same app, made for macOS 12 and later. **It is not on the download page yet:** it opens and passes its tests on a
Mac, but has not been used on a MacBook with a phone yet. This is how it will work.

1. Open `Sidelap.zip`, move **Sidelap** to Applications and open it. macOS stops it once, because it doesn't
   come from a registered developer. Go to **System Settings > Privacy & Security**, scroll down and click **Open
   Anyway**.
2. **Approve** the network you're on.
3. **Let your phone press keys**: the window opens the right list in System Settings, where you turn on Sidelap.
   After an update, remove it from that list and turn it on again if your phone's buttons stop working.
4. **Scan the code** with your phone's camera.

Its icon is in the menu bar at the top. Click it to open the window or to quit.

What is different:

- **No volume or output per app**, **no song titles** and **no sound on the phone.** macOS doesn't share these, so the Sound page shows the main volume, the
  outputs, and play, next and previous.
- **YouTube can't move to the phone**, for the same reason. Your own videos play there, without pictures in the list.
- **App buttons** bring back all windows of an open app, with the one you used last in front.
- **Play/Pause** presses the media key, and macOS picks the player. After pausing, the phone can go on saying "Pause"
  for a while, because many apps keep their sound open.
- **Call mode** moves all sound to your headphones, because a Mac has no separate output for calls.
- **Brightness** is for the MacBook's own screen.
- **Networks** are shown by their router's address, such as "Wi-Fi (192.168.1.1)".
- **The background** is Apple's standard picture if you use one of its moving wallpapers.
- Its files are in `~/Library/Application Support/Sidelap`.

Worth trying first on a real Mac: shortcuts such as Last app and Space left, typing a long text, call mode with Music or
Spotify, and the menu bar icon.

## The look

In the Glass theme the background is your laptop's own wallpaper, darkened so text stays readable. It changes when you change your wallpaper
and reopen the deck. If your phone has Reduce Transparency on, the glass becomes solid.

## Good to know

- **Play/Pause works on whatever is playing**, and Play brings back whatever played last. Some YouTube tabs ignore Windows' media commands, so for YouTube the deck presses the page's own button. That needs YouTube in English, and in front in its browser window (other windows can cover it).
- **The phone's screen turns off by itself.** To keep the deck lit, turn that off while you use it. On an iPhone: Settings > Display & Brightness > Auto-Lock > Never.
- **The deck can lock the laptop but not unlock it.** Windows ignores remote keys on the lock screen, and in windows running as administrator.
- **Anyone with your deck link on an approved network can control the laptop.** If someone else may have it, or you lost a phone, click **New link** in the app's window. The old one stops working at once, and you scan the new code with the devices you still use.
- The connection is not encrypted, which is why networks need approval. In public, use your hotspot or the cable.
- If you open the deck on your phone on a shared Wi-Fi, someone there could still see the link. It won't work for them there, but make a new link if you're worried.
- The names of songs, videos and coding sessions, what coding agents ask, and what Claude said last in a session you tap go to your phone and nowhere else.
- A phone with your link can hear what the laptop plays and watch the videos in the **Videos** list. There is nothing for the microphone or for other files, but whoever has the link can also open things with the keys and the trackpad.
- A YouTube video on your phone comes from YouTube, which learns the laptop's name on your network but not your link. The laptop also gets the picture of the video you have open from there, while a phone is connected.
- If something goes wrong, look in `data\log.txt`. It never contains what you type.
