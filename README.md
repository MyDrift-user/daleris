<div align="center">

<img src="assets/logo.png" width="128" alt="Daleris logo">

# Daleris

**A file explorer built for speed, with everything you expect from a modern one.**

Native, written in Rust, with no web view and no runtime to install.

[![CI](https://github.com/MyDrift-user/daleris/actions/workflows/ci.yml/badge.svg)](https://github.com/MyDrift-user/daleris/actions/workflows/ci.yml)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-4CA3FF)
![Rust](https://img.shields.io/badge/rust-2024-CE422B?logo=rust&logoColor=white)
![UI](https://img.shields.io/badge/UI-egui-4C6EF5)
![License](https://img.shields.io/badge/license-GPL--3.0-blue)

<img src="assets/screenshots/explorer-look.png" width="820" alt="Daleris looking like Windows Explorer, with a photo in the preview pane">

</div>

---

## 💡 Why Daleris

- **It's fast.** A native program, no web view. Big folders list as they load, folder sizes count in the background, search answers from an index in milliseconds, and Win + E shows a window in about 50 ms.
- **It feels like home.** On Windows it looks like File Explorer out of the box, with Windows's own icons, right-click menu and Mica. Or give it a look of its own.
- **You see what's happening.** Copies and moves show on the files themselves, and you see who has a file open, on this PC or on a share.
- **It never hangs on a server.** A share that's down says so in plain words and keeps trying, while the rest of the window works.
- **It's yours to shape,** from the ribbon bar and the right-click menu to the sidebar and what search leaves out.
- **It speaks your language:** English, German or Italian, following Windows.
- **It's ready for organizations:** every setting can be fixed or preset by Group Policy, and it can stand in for File Explorer.
- **It's free and open source,** for Windows, Linux and macOS.

## ✨ Features

### 🪟 Looks like Explorer, or like itself
Out of the box on Windows, Daleris has Explorer's colours, lines, Mica, icons and compact rows. One click in **Settings > Appearance** gives it Daleris's own look instead, with its own icon set, a dark or light theme and an accent colour; each part stays a setting of its own.

<p align="center"><img src="assets/screenshots/daleris-look.png" width="820" alt="Daleris's own look in dark, with photo thumbnails"></p>

### 📦 See what's happening to your files
Copies, moves and deletes work on many files at once, several times as fast as File Explorer with lots of small files. They run in a window of their own that you can pause, stop and undo, and that carries on when you close Daleris. It floats, keeps to a corner of the screen, or stays away; every Daleris window shows how far they are at the bottom. On the item itself a ring fills with its progress, with badges for where it's copied from and what's being written. A name that's taken or a file that's open somewhere never holds up the rest.

<p align="center"><img src="assets/screenshots/copying.png" width="512" alt="A folder being copied, with a progress ring on the copy, and the window with its speed"></p>

**Who has a file open** shows as a picture next to its name: programs on this PC, people named by Office's and LibreOffice's lock files, and, on a network share, other people's Daleris, with what they copy, move or delete there, if they've switched that on in **Settings > General**. Point at it for who, in which program and since when.

<p align="center"><img src="assets/screenshots/who-has-it-open.png" width="733" alt="Initials next to two files, and a tooltip saying Ana Müller has one open in Office"></p>

**Dragging** says where things go before you let go, onto folders, tabs, the sidebar or any part of the path: in the accent colour when they can go there, orange when it needs administrator rights (Windows asks for them when you let go), and red when they can't, with why.

<p align="center"><img src="assets/screenshots/dropping.png" width="772" alt="Three drops: allowed into a folder, needing administrator rights for a shared drive, and impossible onto an empty DVD drive"></p>

### ⚡ Fast search
A parallel crawler builds a compact in-memory index of the folder. The first search streams matches while it crawls, and every later keystroke searches the finished index on all CPU cores. Folders you never want searched, such as app data or `node_modules`, are left out by default.

<p align="center"><img src="assets/screenshots/search.png" width="820" alt="Search results for every picture under a folder, found in about three milliseconds"></p>

| Query | Finds |
|---|---|
| `report` | names containing "report" |
| `"final report"` | that exact text |
| `*.log` or `img_??` | wildcard matches |
| `-draft` | leaves out names containing "draft" |
| `ext:pdf` | files of one type |
| `kind:image` | pictures, and likewise `video`, `audio`, `doc`, `code`, `archive`, `app`, `folder` |
| `size:>100mb` or `size:1g..5g` | files by size |
| `modified:today` or `date:>2026-01-01` | files by date |
| `hidden:yes` | hidden items |
| `/^img_\d+/` or `re:^img_\d+` | regular expressions |
| `content:budget` or `content:"two words"` | files with that in their text: text files, Word, Excel, PowerPoint, OpenDocument and PDF files. A switch in the search box looks for every word in there too |

The **filter panel** narrows the folder by kind, extension, date, size and name, without typing a query.

<p align="center"><img src="assets/screenshots/filter.png" width="411" alt="The filter panel, with kinds, the folder's extensions, dates and sizes"></p>

**Saved searches** keep all of it under a name in the sidebar: the text, where it looks, its switches and the filter. Save one with the button in the search box or `Ctrl+S`; a click runs it afresh.

### 🎨 Make it yours
- Daleris's look or Explorer's, dark, light or following Windows, with a choice of accent colours
- Icon packs: Objects and Sheets, drawn for Daleris with icons for over 700 file types, for files known by name such as AGENTS.md or vite.config.ts, and for 1,700 folder names from AppData to node_modules, also as a word in a longer name (a switch turns the folder ones off), Phosphor, the real Windows icons on Windows, or your own pack made from PNG files
- A sidebar, ribbon bar and right-click menu you drag into shape: Settings shows each as it is, with a tray for what's hidden. In the menu, set your own dividers and gather items in submenus you name yourself. Add your own commands to the menu, using `{path}`, `{paths}`, `{name}` and `{dir}`, and give them icons, also your own as SVG
- No tabs at all, if you like a window for each folder better, or where new tabs open
- Two app icons to choose from, for the title bar, the taskbar and your shortcuts
- Which switches the search box shows, whether the logo is the settings button, and a custom title bar or the standard one, on Linux with the window buttons your desktop uses

<p align="center"><img src="assets/screenshots/settings.png" width="820" alt="Settings, Appearance: language, look, theme and accent colour"></p>

<p align="center"><img src="assets/screenshots/ribbon-bar.png" width="820" alt="Settings, Ribbon bar"></p>

### 🌍 Speaks your language
English, German and Italian, following the language Windows is shown in, or chosen in **Settings > General**. Numbers and dates are written the way each language writes them, and the installers follow Windows's language too.

<p align="center"><img src="assets/screenshots/german.png" width="820" alt="A folder in German"></p>

### 🗂️ Everyday file management
- Tabs that open This PC, Home or a folder of your choice, with back, forward and up, an editable address bar, and tabs you can drag into a window of their own
- The address bar offers the places you were in lately and completes folders as you type, with `Tab`, and the search box your last searches
- List and large icon views, with resizable columns, and Ctrl with the mouse wheel to make just the files larger or smaller
- A Sort menu with name, dates, type, extension and size, and **Folders first** as its own switch. Each folder keeps the sort you choose for it, and Downloads opens newest first
- A filter panel for kind, extension, date, size and name, per tab, showing how much of the folder it leaves on screen
- Folder sizes counted in the background
- Two folders side by side, to drag, copy or move between them
- A shelf above the bottom bar, shared by all windows, for files and folders from several places: collect them there, then copy or move them together to where you go
- Space shows the selected item large, over the window: pictures, text, folders and archives
- PDFs with all their pages, zoom, search and text to copy, and films and music with a player. On Linux the player needs mpv's library (`libmpv2` on Debian and Ubuntu, `mpv-libs` on Fedora, `mpv` on Arch)
- On Windows, the previews that Office and other programs install for Explorer work there too
- Preview pane for pictures, text files and folder summaries, plus a details panel for files
- ZIP, 7z, RAR and tar archives open like folders, locked ones too: look inside, preview, search and take out what you need. "Extract to" and "Compress to" are in the right-click menu, for ZIP, 7z, tar, tar.gz, tar.xz, tar.zst and tar.bz2, with a password for ZIP and 7z if you like
- A download manager: several connections for a large file, a queue, pause and go on also after a restart, a speed limit, checksums, and folders by type if you like
- Torrents are downloads like any other: open a magnet link or a .torrent file, choose the files you want, and pause, limit and find them in the same list. Whether a finished one is shared with others is up to you, and off to begin with
- A [browser extension](extension/README.md) hands downloads from Chrome, Edge, Brave, Chromium, Vivaldi and Firefox to Daleris, with your sign-in to the site, and clones repositories with one click on GitHub, GitLab, Forgejo, Gitea and servers of your own
- A history of what was done to files, by day and with search: find where something went, see which site a download is from, and take back a rename, a move or a delete days later
- Find duplicates in one or more folders: files that are the same to the last byte, with what frees the most at the top. Keep the newest, the oldest or the ones in one folder, and the rest goes to the Recycle Bin. The last copy always stays
- Git, when it's installed: marks on what's changed, new, staged or in conflict, the branch in the bottom bar with how far it's ahead and behind, each item's last commit in columns, and links to exactly that file on GitHub, GitLab, Forgejo or Gitea. A repository from somebody else can't run anything by being looked at
- Clone a repository from its address, switch between branches or make one, fetch, pull and push, all from the bottom bar and the right-click menu. Git signs in as it does in your terminal. A pull only goes forward, a push never overwrites, and what doesn't fit is left for your Git client
- Stash what's changed, new files too, with a name or without. Each branch has its own stashes in the menu, whichever program made them, and those of other branches are a step further. Where a switch or a pull would lose changes, one click stashes them first, or takes them along when they fit. A stash is only removed once everything in it is back
- Rename many files at once (`F2` with several selected): numbers, dates, find and replace, upper and lower case, with every new name shown first
- Cut, copy, paste, rename and delete, including drag and drop onto folders, tabs, the sidebar and any part of the path
- Select by dragging a rectangle from empty space, and rename by clicking the name of the selected item again, as in Explorer
- The mouse's side buttons go back and forward
- Paste or drop files from apps that hand them over without a path on disk, such as TeamViewer, AnyDesk, Remote Desktop, mail apps and archive managers
- Ribbon commands in colour, as Explorer draws them: new in the accent colour, cut and copy blue, paste yellow, rename green, delete red. One switch in **Settings > Ribbon bar** makes them plain

<p align="center"><img src="assets/screenshots/rectangle-selection.png" width="820" alt="Seven invoices selected by dragging a rectangle across the list, in the dark theme, with the ribbon's commands in colour"></p>

### 🐧 Drives on Linux
This PC lists what a person would call a drive: the system, `/home`, USB sticks and disks under `/media`, `/run/media` and `/mnt`, and network shares wherever they're mounted. What a container, snap or flatpak mounts for itself stays out.

<p align="center"><img src="assets/screenshots/linux-drives.png" width="820" alt="This PC on Linux with the system drive, a USB stick and a backup disk, each with its free space"></p>

### ☁️ Cloud and network drives
- OneDrive, Google Drive, Dropbox and iCloud Drive folders appear in the sidebar
- On Windows, **Always keep on this device** and **Free up space** work directly from the menu
- Files that are only in the cloud aren't downloaded just to show a preview
- Eject USB sticks, cards, discs and USB disks with the button next to them
- SFTP, FTP and WebDAV servers, with Nextcloud and ownCloud, open like any folder on every system, with nothing else to install: right-click **Network** in the sidebar, or type `sftp://me@server/folder` in the address bar. Only Daleris sees them, so a file opened from there is a copy, which goes back when you've saved it
- SMB shares: a drive letter on Windows, mounted by the desktop on Linux and macOS
- A server that's down never holds up the window: a folder says what it's waiting for, says in plain words what went wrong, keeps trying, and opens once the server answers. Unavailable drives look it in the sidebar and come back by themselves
- A drive locked by BitLocker says so, and opens once you unlock it

<p align="center"><img src="assets/screenshots/network.png" width="500" alt="A share that didn't accept the sign-in, with Sign in, Saved passwords, Try again and Back"></p>

### 🖱️ Native Windows integration
The real Windows icons, thumbnails and right-click menu, so your shell extensions keep working, and right-clicking the title bar gives Windows's own window menu.

### 🪟 Stands in for File Explorer (Windows, optional)
Under **Settings > Windows Explorer** there are separate switches, all off by default, to open folders in Daleris, make Win + E open it, select the file on "Show in folder", open new folders as tabs in the running window, show Daleris for apps' Open and Save dialogs, and send an ordinary file dialog to the folder Daleris shows with Ctrl + G. Each switch shows with an icon whether it's really active, and explains itself when you point at it. [What each one does, and its limits.](#-windows-explorer-integration)

<p align="center"><img src="assets/screenshots/explorer-settings.png" width="820" alt="Settings, Windows Explorer: a short switch for each way Daleris can stand in for File Explorer"></p>

- **Win + E without the wait.** With Win + E going to Daleris, one copy waits from sign-in with its window already made, so the shortcut shows it in about 50 ms (31 to 67 ms measured) instead of the 160 to 290 ms it takes to start the program. It takes about 65 MB while it waits, and has a switch of its own
- **Phones and cameras** plugged in over USB open in Daleris when folders do
- **Browsers' upload dialogs** are Daleris too: Edge's and Chrome's, as well as Store apps such as Notepad

<p align="center"><img src="assets/screenshots/upload-dialog.png" width="820" alt="Daleris as Edge's dialog for choosing photos to upload"></p>

### 🏢 Ready for IT departments
You can manage every setting as a fixed value or a default, including the language and what search never finds: on Windows through **Group Policy (ADMX/ADML in English, German and Italian)** or Group Policy Preferences, and on Linux and macOS through a file only administrators can change. Open windows pick up changes within 30 seconds. See [`PolicyDefinitions/README.txt`](PolicyDefinitions/README.txt).

<p align="center"><img src="assets/screenshots/managed.png" width="820" alt="Settings with some switches greyed out and a lock beside each one your organization manages"></p>

## ⌨️ Keyboard shortcuts

These are the keys as they come, File Explorer's where it has them too. **Settings > Keyboard shortcuts** changes any of them. `Ctrl` is `Cmd` on macOS.

| Keys | Action |
|---|---|
| `Ctrl+T` / `Ctrl+W` or `Ctrl+F4` | New tab / close tab |
| `Ctrl+Shift+T` | Open the last closed tab again |
| `Ctrl+Shift+K` | New tab in the same folder |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next tab / the one before |
| `Ctrl+1`…`Ctrl+9` | Jump to a tab (`9` is the last one) |
| `Ctrl+N` | This folder in a new window |
| `F11` | Maximize the window, or back |
| `Ctrl+F`, `Ctrl+E` or `F3` | Search |
| `Ctrl+S` | Save the search |
| `Ctrl+L`, `Alt+D` or `F4` | Edit the address |
| `Alt+Left` / `Alt+Right` / `Alt+Up` | Back / forward / up, also the mouse's side buttons for back and forward |
| `Backspace` | Up, too |
| `F5` or `Ctrl+R` | Refresh |
| `F6` | Two panes, and from one to the other |
| `F7` | To the shelf, and from it to closed. There, the arrow keys select, `Enter` opens, `Delete` takes off the shelf, `Tab` goes on to its buttons and `Esc` back to the files |
| `Shift+F7` | Put what's selected on the shelf |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste, also `Ctrl+Insert` and `Shift+Insert` |
| `Ctrl+Shift+C` | Copy the path |
| `Ctrl+A` | Select all |
| `Enter` / `Ctrl+Enter` | Open / open a folder in a new tab |
| `Alt+Enter` | Properties |
| Menu key | The right-click menu. `Shift+F10` opens Windows's classic one |
| `Delete` or `Ctrl+D` | To the Recycle Bin (`Cmd+Backspace` on macOS) |
| `Shift+Delete` | Delete for good, after asking (`Shift+Backspace` on a Mac without a Delete key) |
| `Ctrl+Z` | Undo the last copy, move, rename or delete |
| `F2` | Rename, also many at once |
| `Space` | Show the selected item large; the arrow keys go on to the next |
| `Ctrl+Shift+N` | New folder |
| `Ctrl+Shift+2` / `Ctrl+Shift+6` | Large icons / details |
| `Ctrl+Shift+.` | Show or hide dotfiles, on Linux and macOS hidden items |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Everything larger / smaller / as usual |
| `Alt+P` | Show or hide the preview pane |
| `Ctrl+J` | Downloads |
| `Ctrl+,` | Settings |

---

## 📦 Install

Download what you need from **[Releases](../../releases)**:

| System | File | What it is |
|---|---|---|
| Windows 10 / 11 (x64) | `...-windows-x64-setup.exe` | Installer, for this PC or just your account |
| | `...-windows-x64.msi` | MSI installer with a setup wizard, or silent for managed deployment |
| | `...-windows-x64-portable.exe` | Portable, runs without installing |
| | `...-windows-x64.zip` | The same portable program, zipped |
| | `...-policy-definitions.zip` | Group Policy templates |
| Linux (x64 or arm64, X11 and Wayland) | `...-linux-*.AppImage` | Runs on most distros without installing |
| | `...-linux-*.deb` | Debian, Ubuntu, Mint and others |
| | `...-linux-*.rpm` | Fedora, openSUSE and others |
| | `...-linux-x64.pkg.tar.zst` | Arch Linux and others |
| | `...-linux-*`, `...-linux-*.tar.gz` | Program, or the same in an archive |
| macOS 11+ (Apple Silicon `arm64` or Intel `x64`) | `...-macos-*.dmg` | Disk image, drag to Applications |
| | `...-macos-*.pkg` | Installer, for managed deployment |
| | `...-macos-*`, `...-macos-*.tar.gz` | Program, or the same in an archive |

Both Windows installers can install for this PC or for just your account. To install without any screens:

```bat
:: For this PC, from an administrator prompt. The folder is optional.
msiexec /i daleris-windows-x64.msi /qn ALLUSERS=1 APPLICATIONFOLDER="D:\Apps\Daleris"
daleris-windows-x64-setup.exe /VERYSILENT /ALLUSERS /DIR="D:\Apps\Daleris"

:: For one account, without admin rights.
msiexec /i daleris-windows-x64.msi /qn ALLUSERS=2 MSIINSTALLPERUSER=1
daleris-windows-x64-setup.exe /VERYSILENT /CURRENTUSER
```

Windows is the main platform. The Linux and macOS packages are tested automatically when they're built, but aren't yet tested in daily use. After downloading an AppImage or plain program, make it runnable with `chmod +x`.

Nothing is signed by a known publisher, so SmartScreen may show a warning on Windows. On macOS, run `xattr -dr com.apple.quarantine "/Applications/Daleris.app"` if it's blocked.

Bug reports for Linux and macOS are especially welcome.

## ⚙️ Settings file and logs

Settings are a plain text file with one `name=value` per line, also shown under **Settings > About & updates**. Open windows read it again when they get focus.

| System | Settings and `icon packs` | Log |
|---|---|---|
| Linux | `~/.config/daleris/` | `~/.local/state/daleris/daleris.log` |
| macOS | `~/Library/Application Support/Daleris/` | `~/Library/Logs/Daleris/daleris.log` |
| Windows | `%APPDATA%\Daleris\` | `%LOCALAPPDATA%\Daleris\logs\daleris.log` |

The log records the system, graphics driver, errors and crashes with a backtrace. Set `DALERIS_LOG=debug` for more detail. **When reporting a crash, please attach this file.**

## 🪟 Windows Explorer integration

Every switch is off until you turn it on, works on its own and only changes your own account (HKCU). `daleris --restore-explorer` removes everything they wrote and nothing else, and uninstalling does the same.

| Switch | How it works | Limits |
|---|---|---|
| Open folders in Daleris | The `Folder` class's `open` and `explore` commands point at a small launcher. A phone or camera plugged in over MTP opens through an AutoPlay handler of Daleris's own, chosen in place of Explorer's "Open device to view files" | Apps that start `explorer.exe` themselves can't be redirected. The Recycle Bin, Control Panel and other places only Explorer can show go to it. A device you set to something else in AutoPlay's own choice afterwards keeps that |
| Win + E opens Daleris | The setting Windows reads for this shortcut | Some Windows builds are reported to skip it |
| Win + E, even if Windows ignores that | A low-level keyboard hook in a small process of its own, started at sign-in | Doesn't see keys while an administrator window is in front. Some anti-cheat software may dislike keyboard hooks |
| Keep a window ready for Win + E (on by default, with a Win + E switch) | One copy of Daleris waits from sign-in with its window made, drawn and cloaked: on no screen, in no taskbar and in no Alt + Tab, drawing nothing. Win + E hands it the place through a pipe of its own and it shows a frame later; the next one starts a few seconds after | About 65 MB of memory while it waits. It goes away when the switch is turned off, Daleris is updated or uninstalled |
| "Show in folder" selects the file | The launcher registers as a shell window for a few seconds so `SHOpenFolderAndSelectItems` can tell it what to select | Undocumented, so an update could stop it. Only the first file of several is selected. `explorer.exe /select,` isn't redirected |
| New folders as tabs in the running window | A named pipe per user and session, with short timeouts | |
| Open and Save dialogs use Daleris | A per-user COM registration of `CLSID_FileOpenDialog` and `CLSID_FileSaveDialog`. Windows loads a small DLL into an app only when it creates one of these dialogs; the DLL starts Daleris as a separate process for the window. Browsers' upload dialogs (Edge, Chrome) and Store desktop apps such as Notepad get it too | Old-style dialogs (`GetOpenFileName`, `SHBrowseForFolder`) build Windows's dialog inside `comdlg32` without asking COM, so only patching code in every app could reach them, which Daleris doesn't do. Elevated apps and apps in a sandbox (an AppContainer, a low-integrity or restricted process) keep the Windows dialog. Controls the app adds are shown too; properties it collects, such as Office's Authors and Tags, aren't editable. Not offered on ARM PCs |
| Ctrl + G in a Windows file dialog | A small process, started at sign-in, watches the foreground window from outside and sends the dialog the path. Loads nothing into the app | Says so if Daleris isn't open. Can't reach apps running as administrator |
| Log file dialog decisions | The DLL writes which apps asked for a dialog, what it decided and why, the controls they added and any interface it doesn't know, to `%LOCALAPPDATA%\Daleris\logs\file-dialogs.log` | An app that isn't in the log never asked Windows for this kind of dialog |

**Games and anti-cheat.** Anti-cheat treats loaded DLLs as suspicious. Windows can't be told to load a COM class for some apps only, so the DLL's first act is to check: anything on the built-in list (Roblox, game launchers, known games and anti-cheat, security software, Windows' own shell), anything in a game store's folder, and anything with an anti-cheat or game engine module loaded gets the plain Windows dialog at once. The DLL is still in that process until COM unloads it, though, if the game itself opens a Windows file dialog, which games rarely do. If you'd rather not take that chance, leave this switch off and use Ctrl + G, which loads nothing. The list is under the switch in Settings, and you can add your own.

The DLL can't take an app down with it: every entry point catches panics, every wait has a time limit, and if Daleris doesn't start, stops responding or dies, the normal Windows dialog appears instead. It isn't signed, so antivirus may question it.

## 🔄 Updates

Daleris looks for a new release at startup and every 6 hours, and installs it by itself unless you turn that off under **Settings > About & updates**. How depends on how it's installed:

| Installed as | How updates land |
|---|---|
| For one account (MSI or `setup.exe`) | Installed silently when you close Daleris |
| For this PC (MSI or `setup.exe`) | A scheduled task, `Daleris Updater`, installs it as SYSTEM once Daleris is closed, within about an hour. No admin prompts. The install folder is locked so only administrators can change it |
| Portable, AppImage, macOS app | Replaces itself, in use from the next start |
| `.deb`, `.rpm`, Arch package | Tells you, then asks for your password when you choose to install |

Every release lists its files' checksums in `latest.json`, signed in `latest.json.sig`. Daleris checks that signature against a key built into it, and refuses anything that doesn't match. Administrators can fix automatic updates on or off with the **AutomaticUpdates** policy, or stop Daleris looking for updates at all with **DisableUpdates**. `daleris --update-now` does an update check from a script.

## 🛠️ Build from source

You need [Rust](https://rustup.rs).

```sh
cargo build --release
```

The program ends up in `target/release/`. On Windows, `cargo build --release --workspace` also builds the launcher and the 64-bit file dialog DLL for the Windows Explorer switches, which look for them next to the program. For 32-bit apps, also build `daleris-dialogs` for `i686-pc-windows-msvc` (or `-gnu`).

On Debian or Ubuntu, install these libraries first:

```sh
sudo apt install libxkbcommon-dev libgl1-mesa-dev libwayland-dev libx11-dev
```

## 🚀 Releasing

Every push is built on all three systems by the CI workflow. Releases only start by hand:

1. Raise `version` in `Cargo.toml` and push. A version can't change once it's released, because updates go by the number.
2. Go to **Actions > Release > Run workflow**. Turning off **Publish** only builds and tests, leaving the files on the run.

Publishing waits for an approval on GitHub, as the signing key is a secret of the protected `release` environment. If that key is lost or leaks, a release signed with the offline backup key can still reach every copy, and replace it.

The workflow builds every download, installs and starts the Linux and macOS packages to test them (Linux on clean distro containers), checks that the Windows installers install and uninstall, tags `v<version>` and publishes a GitHub Release with the downloads. 

## 🗺️ Project layout

```
src/
  main.rs                 entry point
  app.rs, app/            the interface: tabs, list, sidebar, menus, properties, settings
  app/picker.rs           Daleris as an app's Open or Save dialog
  app/transfers.rs        the process and window for file transfers
  fileops.rs              copying, moving, deleting and undoing, on many files at once
  recycled.rs             putting things back from the Recycle Bin
  remote/                 SFTP, FTP and WebDAV servers; installer/test/servers.sh starts some to test with
  theme.rs                colours, icons and logo
  search.rs               parallel crawler, index and query language
  listing.rs              sorting and the filter panel
  dirsize.rs              background folder sizes
  git.rs, git/            what the installed git says about a folder, what it does with servers and branches, and what keeps it from running anything
  bg.rs                   background work that may hang on a server nobody answers for
  fscommon.rs             file system types every platform shares
  fsx.rs, shell.rs        Windows file system and shell integration
  fsx_unix.rs, shell_unix.rs  the same for Linux and macOS
  policy.rs               Group Policy, and the policy file on Linux and macOS
  update.rs               signed updates from GitHub releases
  logging.rs              the log file and crash capture
  integration*.rs         the Windows Explorer switches
crates/
  integration/            what the program, launcher and DLL share
  open/                   the launcher Windows runs for folders and Win + E
  dialogs/                the file dialog DLL
  shell-test/             a test program that does what apps do with the shell
PolicyDefinitions/        ADMX / ADML templates
assets/logos/             the logos as SVG; build.sh makes the app and installer icons from them
installer/                setup.exe (Inno Setup) and MSI (WiX) definitions
  windows/                packaging, installer tests and the update test
  linux/, macos/          AppImage, deb, rpm, Arch, dmg and pkg packaging and tests
```

## 📄 License

Copyright (C) 2026 MyDrift. Daleris is free software, released under the [GNU General Public License v3.0](LICENSE). The optional Phosphor icon pack and the Linux and macOS toolbar use [Phosphor](https://phosphoricons.com), which is MIT licensed. The licences of these icons and of every library Daleris is built with are in [the notices](THIRD-PARTY-NOTICES.txt).

---

<div align="center">
<sub>Made with 🦀 Rust and <a href="https://github.com/emilk/egui">egui</a>.</sub>
</div>
