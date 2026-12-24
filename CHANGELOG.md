# Changelog

What changed in each release, newest first. Releases before 0.10.0 are on the
[releases page](https://github.com/odexion/ztorrent/releases).

## 0.10.2 — 2026-12-24

### Changed

- **Windows and Linux have the same slim title bar as the Mac**, with the version
  and updates in it. On Linux the window had no title bar at all on some desktops.

### Fixed

- **Internet Archive downloads finish.** They could stall just short of the end,
  because the Archive hands each file over to another server.
- **Secure trackers and web seeds work on a new Windows.** Windows only stores some
  certificates once a program has needed them, and until then such a download
  could sit at 0% without a word.
- The buttons of Add New Torrent stay in view when a torrent has a long comment or
  many files.
- The window opens where it can be reached, not partly off the screen, and goes
  back to its normal size after being maximised.
- On Windows with Hyper-V, WSL or Docker, a random port could be one that Windows
  keeps for itself, leaving peers no way to connect.
- On Linux, the installer script finds the app's icon, the dock shows it, and its
  advice about FUSE is right for current systems.
- On Linux, the old version no longer stays mounted after an update.

## 0.10.1 — 2026-12-23

### Fixed

- **ztorrent starts on a clean Windows.** It needed Microsoft's Visual C++ runtime,
  which Windows does not come with, and stopped with "VCRUNTIME140.dll was not
  found". The runtime is now part of the app.
- A magnet link opened while ztorrent is already running reaches it, on Windows
  and Linux. It used to do nothing.
- Uninstalling on Windows also removes the magnet link and `.torrent` file
  registrations.
- The PowerShell installer picks the Arm64 build on an Arm PC even when it is
  started from an x64 program.

## 0.10.0 — 2026-12-12

### Added

- **Set Location…**, in the Torrent menu and on a right-click: when a torrent's
  files have moved, choose the folder they are in now and it carries on from
  there. It checks that they are there first, and moves nothing itself.
- **Adding a torrent again merges it** into the one in the list. New trackers, web
  seeds and peers go to the existing torrent, and a `.torrent` file completes a
  magnet still looking for its metadata. Private torrents keep to their own
  trackers.
- **Errors you can act on.** A torrent whose files were moved, renamed or deleted,
  whose drive is not connected, whose disk is full or whose folder cannot be
  written to stops and says so in the list, and in a notification.

### Changed

- Every group of trackers is contacted, not only the first that answers.
- Force Re-Check on a torrent whose files are gone downloads them again. Starting
  it no longer does that by itself.
- Opening a file or folder that is not there says so instead of doing nothing.

### Fixed

- Torrents that met a full disk said "Downloading" but never downloaded again,
  even after space was freed and ztorrent restarted. They now go on by themselves
  once there is room, and ones already stuck recover on the next start.
- Force Re-Check stayed at "Checking" on a paused torrent, and checked nothing on
  a stopped one.
- A failed torrent kept its place in the queue, and pausing one did not let the
  next start.
- Torrents held because the bound network interface was down came back paused after
  a restart, and Start could get round the hold.
- Trackers added to a stopped torrent were dropped, and `udp://` trackers were lost
  after using a proxy.
- A crash soon after a download finished could cause it to be checked all over
  again.
- The torrent list is saved again after a failed save, rather than losing the
  change.
- Space starts a torrent that stopped on an error; it used to pause it.
