<p align="center">
  <img src="docs/images/logo.png" alt="" width="128">
</p>

# ztorrent

A free BitTorrent client for macOS, Windows and Linux. Open a torrent, watch it
download, find your files in your Downloads folder.

## Install it in one line

**macOS and Linux**

```bash
curl -fsSL https://raw.githubusercontent.com/odexion/ztorrent/main/scripts/install.sh | sh
```

**Windows** — in PowerShell

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://raw.githubusercontent.com/odexion/ztorrent/main/scripts/install.ps1 | iex"
```

Neither needs administrator rights. The Windows one installs for your user only
and checks the download against the SHA-256 GitHub publishes for it; it turns
nothing off in Windows to do that. The warning further down is what a *browser*
download earns, and a file fetched this way was never marked as one.

![The ztorrent window, downloading Sintel, Tears of Steel, Big Buck Bunny and a Debian installer image](docs/images/screenshot.png)

## Or download it yourself

**macOS** — download for [Apple silicon][mac-arm] or [Intel][mac-x64].

Open the downloaded file and drag ztorrent into Applications. (Not sure which one?
Apple menu ▸ About This Mac. "Apple M1/M2/M3" means Apple silicon.)

**Windows** — [download the installer][win].

Run it and follow the prompts.

**Linux** — download the [AppImage][linux-appimage], or a [.deb][linux-deb] for Debian
and Ubuntu.

Make the AppImage executable (right-click ▸ Properties ▸ Permissions) and double-click it.

All downloads are on the [releases page](https://github.com/odexion/ztorrent/releases).

### First time you open it

ztorrent isn't signed with a paid developer certificate, so your computer will warn
you that it's from an unidentified developer. This is expected.

- **macOS** — right-click the app and choose **Open**, then **Open** again. Only needed once.
- **Windows** — click **More info**, then **Run anyway**.

## Using it

**Add a torrent** any of these ways:

- Drag a `.torrent` file onto the window
- **File ▸ Add Torrent…** and pick a file
- Copy a magnet link, then **File ▸ Add from URL…**
- Double-click a `.torrent` file anywhere on your computer
- **File ▸ Search Online…** (the globe button), search, and click **Add** on a result

Then pick where to save it and click OK. That's it — the download starts, and the
bar under its name fills up as it goes.

Files land in your Downloads folder unless you choose somewhere else. Downloads
resume by themselves when you reopen the app, so it's safe to quit partway through.

**Handy to know**

| | |
|---|---|
| Space | Pause or resume whatever is selected |
| ⌘F / Ctrl+F | Search your list (the box above it) |
| ⇧⌘F / Ctrl+Shift+F | Search online |
| ⌘L / Ctrl+L | Switch between light and dark |
| Right-click a torrent | Open the folder, copy the magnet link, remove it |
| Bottom of the window | Your current download and upload speeds |

There are more shortcuts under each menu, and everything has a right-click menu.

### Searching online

**Search Online** looks through the [Internet Archive](https://archive.org), a
library of free, legal films, music, books and software, plus any sources you
choose. ztorrent comes with no third-party torrent sites. To add a site you use,
click **Sources** in the search window, then **Add a source…**, and paste the site's
search address with `{query}` where the words go:
`https://example.org/api?q={query}`. You can also connect your own Jackett or
Prowlarr. The walkthrough is in [docs/search-sources.md](docs/search-sources.md).

Something you look for again and again, like a show you follow? Type it and click
the ☆ next to the search box. It joins a row of favourites under the box: one click
searches it again, and the × takes it off.

### Labels

Give a torrent a label from its right-click menu, or drag it onto a label in the
sidebar. A torrent can have several, and each shows as its own coloured icon next to
the name; hover one to see which it is. Right-click a label in the sidebar to change
its icon and colour, or to delete it. The **Labels** menu does the same, and can
clear every label from the selected torrents. Deleting a label only takes it off
the torrents; the torrents and their files stay.

### Updates

ztorrent checks for a new version in the background. When one is out, the bottom-right
of the window offers it; it downloads quietly and then reads **Restart to update**.
Click it and ztorrent closes, swaps itself for the new version and opens again. Your
downloads pick up where they left off.

Nothing is installed until you click, and you can turn the whole thing off in
**Preferences ▸ General ▸ Updates**. To check by hand, use **Check for Updates…**
(in the ztorrent menu on macOS, under Help elsewhere).

## What it can do

- Downloads from `.torrent` files and magnet links
- Pause, resume, and queue up as many as you like
- Pick which files inside a torrent you actually want
- Speed limits, so it doesn't hog your connection
- Labels (several per torrent, each with its own icon and colour) and filters to keep a long list tidy
- Light and dark themes
- Optional privacy routing through a proxy or VPN connection
- Make your own torrents to share
- Search online, with sources you choose and favourite searches one click away
- Tells you when a new version is out, and updates itself when you say so

## Something not working?

**The app won't open on macOS** — right-click it and choose Open (see above).

**The AppImage won't start on Linux** — it needs a system library called libfuse2.
On Debian or Ubuntu: `sudo apt install libfuse2`.

**Nothing is downloading** — a torrent needs other people online sharing it. Try one
of the well-shared samples in `sample-torrents/` to check the app itself is fine.

## Anything else

Built with [libtorrent](https://libtorrent.org) and [GPUI](https://www.gpui.rs), in Rust.
Developer notes — building, architecture, privacy internals — are in
[docs/development.md](docs/development.md).

MIT licensed. Please only share files you have the right to share.
See the [legal disclaimer](LEGAL.md) and the [privacy notice](PRIVACY.md).

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io),
certificate by [SignPath Foundation](https://signpath.org).

The Windows app and installer are signed from this repository's GitHub Actions
builds, and only for a release tag.

- Committers and reviewers: [the odexion members](https://github.com/orgs/odexion/people)
- Approvers: [@Zaf4](https://github.com/Zaf4)

Changes from anyone else are merged only after a committer has reviewed them.

**Privacy.** ztorrent collects nothing about you: no accounts, analytics or
telemetry. It connects to other computers only to do what you ask of it: to the
trackers, peers and DHT of the torrents you add; to the search sources you turn
on, when you search; and to GitHub, to check for a new version (turn that off in
**Preferences ▸ General ▸ Updates**). The full notice is in [PRIVACY.md](PRIVACY.md).

[mac-arm]: https://github.com/odexion/ztorrent/releases/download/v0.8.1/ztorrent-0.8.1-mac-arm64.dmg
[mac-x64]: https://github.com/odexion/ztorrent/releases/download/v0.8.1/ztorrent-0.8.1-mac-x64.dmg
[win]: https://github.com/odexion/ztorrent/releases/download/v0.8.1/ztorrent-0.8.1-win-x64.exe
[linux-appimage]: https://github.com/odexion/ztorrent/releases/download/v0.8.1/ztorrent-0.8.1-linux-x86_64.AppImage
[linux-deb]: https://github.com/odexion/ztorrent/releases/download/v0.8.1/ztorrent-0.8.1-linux-amd64.deb
