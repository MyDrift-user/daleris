<div align="center">

<img src="assets/logo.png" width="128" alt="Daleris logo">

# Daleris

**A file explorer for Windows that looks and works like the one you know,<br>and does a good deal more.**

It's free, open source, and also runs on Linux and macOS.

[![CI](https://github.com/MyDrift-user/daleris/actions/workflows/ci.yml/badge.svg)](https://github.com/MyDrift-user/daleris/actions/workflows/ci.yml)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-4CA3FF)](docs/install.md)
![Rust](https://img.shields.io/badge/rust-2024-CE422B?logo=rust&logoColor=white)
![UI](https://img.shields.io/badge/UI-egui-4C6EF5)
[![License](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

**[Download](../../releases)** | [Installing and updates](docs/install.md) | [Keyboard shortcuts](docs/shortcuts.md) | [What's new](CHANGELOG.md)

</div>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/loop-still.webp">
  <source type="image/avif" srcset="assets/loop.avif">
  <img src="assets/loop.webp" alt="File Explorer and Daleris side by side with the same photos. The space bar is pressed in both, and only Daleris opens the photo.">
</picture>

![A folder of holiday photos in Daleris on Windows 11, with tabs, the sidebar, the ribbon bar and the preview pane](assets/screenshots/explorer.webp)

This is Daleris as it comes on Windows 11: Windows's own icons, colours and right-click menu. There's nothing to learn before you can use it.

## Every day

### Press Space to look inside

Space shows the selected file large, without opening a program. Pictures, text, PDFs with all their pages, films and music, folders and archives. The arrow keys go on to the next one, Space closes it again.

![A PDF shown large over the file list, with its pages, zoom and search](assets/screenshots/space.webp)

With Office on your PC, Word and Excel files open the same way.

![An Excel budget with its chart, shown large with Space](assets/screenshots/space-excel.webp)

### Copies you can follow

Copying runs in a small window of its own. Pause it, stop it, or close Daleris while it goes on. If a name is taken or a file is open somewhere, the rest carries on and you're asked about that one. `Ctrl+Z` takes the whole copy back.

![A folder being copied, with a ring on the folder showing how far it is, and the window with speed and time left](assets/screenshots/copying.webp)

Lots of small files go several times as fast as in File Explorer: 20,000 of them, 73.5 MB, took 5.8 seconds instead of 44.4. That's Windows 11 with its virus scanner on, each on its own, the middle of three runs.

### See why a file is locked

When somebody has a file open, their picture is next to its name. Point at it to see who it is, in which program and since when. That works for programs on your PC, and for Office and LibreOffice files on a network share.

![Initials next to two files, and a tooltip that says who has one of them open in Office](assets/screenshots/who-has-it-open.webp)

### Two folders side by side

`F6` splits the window. Drag from one side to the other, or use **Copy to** and **Move to** in the right-click menu.

![Two folders next to each other in one window](assets/screenshots/two-panes.webp)

### Tabs that come back

`Ctrl+Shift+T` opens the tab you closed by mistake, as in a browser, with its Back and Forward. Drag a tab out and it's a window of its own.

### Know where it will land

While you drag, Daleris says what letting go will do. Blue is fine, orange needs administrator rights, red doesn't work, and it tells you why.

![Dragging a file onto a folder, with the hint Move 1 item to Recipes](assets/screenshots/dropping.webp)

![Dragging a file onto the C: drive, with an orange hint that this needs administrator rights](assets/screenshots/dropping-admin.webp)

## Finding things and tidying up

### Search that keeps up with your typing

Results show while you type. Look for a name, or be more exact: `kind:image modified:today`, `size:>100mb`, `ext:pdf invoice`. [All you can write](docs/search.md)

![The word lake in the search box, and the photos it finds in several folders](assets/screenshots/search.webp)

### Look inside the files too

Forgot what the file was called, but know a word in it? Switch on the page sign in the search box. Daleris then reads text files, Word, Excel, PowerPoint, OpenDocument and PDFs, and shows the line it found.

![Files found by a word in their text, each with the line it's in](assets/screenshots/inside.webp)

### Keep a search

`Ctrl+S` puts a search in the sidebar. One click runs it again, with the files that are there now.

### Find duplicates

Lists files that are the same to the last byte, whatever they're called, with what frees the most space at the top. Keep the newest, the oldest, or the ones in one folder. The others go to the Recycle Bin, and one copy always stays.

![Groups of identical photos, with the copies to delete ticked](assets/screenshots/duplicates.webp)

### Put things on the shelf

Collect files from different folders on a strip at the bottom of the window. When you have them all, copy or move them together. The shelf is the same in every window and still there tomorrow.

![A photo, a PDF and a film from different folders on the shelf, with the buttons Copy here, Move here and Clear shelf](assets/screenshots/shelf.webp)

### Rename many at once

Select them and press `F2`. Number them, put the date in, find and replace, change upper and lower case. You see every new name before anything happens.

![The dialog for renaming many files, with old and new names side by side](assets/screenshots/rename.webp)

### Take it back, even days later

**Settings > History** lists what was renamed, moved, copied and deleted, by day. Find where a file went, or undo it from there. It stays on your PC.

![The history of today: a file copied, three deleted, two moved](assets/screenshots/history.webp)

## Archives and downloads

### Archives are folders

Open a ZIP, 7z, RAR or tar file like any folder. Look around, search, preview, and drag out just what you need. Ones with a password ask for it. **Compress to** makes ZIP, 7z and tar files, with a password for ZIP and 7z if you like.

![Inside a ZIP file, with a picture from it in the preview pane](assets/screenshots/archive.webp)

### A download manager

`Ctrl+J` opens your downloads. Large files come over several connections at once. Pause one today and go on tomorrow, also after a restart. Set a speed limit, how many run at the same time, and a folder for each type of file. Paste a whole list of addresses, or a checksum to be sure the file is the right one.

![Downloads: three running with speed and time left, two waiting](assets/screenshots/downloads.webp)

### Straight from your browser

The [browser extension](extension/README.md) for Chrome, Edge, Brave, Chromium, Vivaldi and Firefox hands downloads to Daleris, together with your sign-in, so files behind a login work too. The button in the toolbar turns it off, everywhere or for one site. A small window says how far a download is, lets you choose another folder, and opens the file when it's done. If Daleris isn't there, the browser downloads as always.

![Download with Daleris in the right-click menu of a link](assets/screenshots/browser-download.webp)

![The extension's toolbar button, with its switches](assets/screenshots/browser-popup.webp)

Get it in the [Chrome Web Store](https://chromewebstore.google.com/detail/dngbiojehmgjloocdnkgkanajmhcjhgp), for Edge, Brave, Chromium and Vivaldi too. For Firefox you [add it by hand](extension/README.md#firefox) for now.

### Torrents

Magnet links and .torrent files are in the same list. You choose which files you want before it starts. Sharing afterwards is off unless you turn it on.

![Choosing which files of a Linux torrent to download](assets/screenshots/torrent.webp)

## Make it yours

One click in **Settings > Appearance** switches from Windows's look to Daleris's own, dark or light, with an accent colour and icons for over 700 types of file.

![Documents in Daleris's own dark look, with coloured folders](assets/screenshots/daleris-look.webp)

Prefer Windows's icons? Keep them, and give the folders Daleris knows by name an icon of their own: Invoices, Travel, Games, node_modules, about 1,700 names in all. That's in **Settings > Icons**.

![Folders such as Family, Health, Invoices and src, each with its own colour and picture](assets/screenshots/folder-icons.webp)

The window can be solid, let Windows's Mica through, or be glass: as clear as you like, and frosted on Windows 11, macOS and KDE.

![The window as light frosted glass over a blue wallpaper](assets/screenshots/glass.webp)

![The same in dark](assets/screenshots/glass-dark.webp)

The sidebar, the ribbon bar and the right-click menu are yours to arrange. Settings shows each as it is, and you drag things to where you want them, or out. Put entries into groups, give them other icons, and add commands of your own.

![Settings, where the entries of the right-click menu are dragged into place](assets/screenshots/right-click-menu.webp)

Every entry can have another icon, also those of other programs and what's in their submenus: one of Daleris's, or any SVG. 7-Zip's come without icons, so Daleris brings some for them. [How to change them, or use them for other programs](docs/menu-icons.md)

![7-Zip's entries in the right-click menu, each with an icon that matches Daleris's](assets/screenshots/7zip-icons.webp)

The keys are File Explorer's where it has them. You can change every one, and Daleris makes sure none does two things.

![Settings, with every command and its keys](assets/screenshots/shortcuts.webp)

Daleris speaks English, German and Italian.

## Servers and the cloud

SFTP, FTP and WebDAV servers, Nextcloud among them, open like any folder. Right-click **Network** in the sidebar, or type an address such as `sftp://me@server/folder`. You can open a file there, change it and put it back, and Daleris never writes over what somebody else changed meanwhile. Passwords are kept in Windows's own store.

![The dialog to add a network place, with a choice of SMB, SFTP, FTP and WebDAV](assets/screenshots/add-server.webp)

Only Daleris sees these servers. Other programs get a copy of a file when you open it from there.

Windows shares work as they always did, but one that's down no longer freezes the window. Daleris says what's wrong, keeps trying, and opens the folder once the server is back. OneDrive, Google Drive, Dropbox and iCloud Drive are in the sidebar, and files that are only in the cloud stay there until you open them.

## Git

You need [Git](https://git-scm.com) installed. All of it can be switched off in **Settings > Git**.

### What changed, at a glance

Changed, new, staged and conflicting files have a small mark. The ribbon bar shows the branch and how far it's ahead or behind. Columns can show each item's last commit, and the right-click menu opens exactly that file on GitHub, GitLab, Forgejo or Gitea.

![A repository with marks on what changed, and each item's last commit in a column](assets/screenshots/git.webp)

### Branches and stashes

Click the branch to switch, make a new one, fetch, pull or push. A pull never makes a merge you didn't ask for, and a push never overwrites.

Not ready to commit? Put your changes aside. Every stash belongs to the branch you made it on, so each branch shows its own and they don't pile up in one long list.

![The branch menu with the stashes of the current branch](assets/screenshots/git-stash.webp)

### Clone with one click

Choose a folder for your projects once. The browser extension then puts **Clone with Daleris** in the clone menu on GitHub, GitLab, Forgejo, Gitea and your own server. If you have the repository already, it says **Open in Daleris**.

![Clone with Daleris in GitHub's Code menu](assets/screenshots/browser-clone.webp)

### Trust this repository

A repository can bring settings that make Git run programs, just by being looked at. Daleris doesn't let it. It shows you which commands they are, and nothing runs until you say so. If they change, you're asked again.

![Daleris listing the command a repository wants to run, with the button Trust this repository](assets/screenshots/git-trust.webp)

## In place of File Explorer

Under **Settings > Windows Explorer** you choose how far Daleris takes over: opening folders, `Win+E`, "Show in folder" from other programs, and the Open and Save dialogs of apps, uploads in Edge and Chrome too. Everything is off until you turn it on, and one command puts it all back. [How each switch works, and where it can't](docs/explorer-integration.md)

![Choosing a photo to upload in Edge, in Daleris instead of the Windows dialog](assets/screenshots/upload-dialog.webp)

## For companies

Every setting can be fixed or given a default through Group Policy, with templates in English, German and Italian. On Linux and macOS a file does the same. There's an MSI for silent installs, and updates need no administrator. [The policies](PolicyDefinitions/README.txt)

![Settings with a lock beside the ones the organization manages](assets/screenshots/managed.webp)

## Install

Get the installer from **[Releases](../../releases)**. On Windows that's `...-windows-x64-setup.exe`, or the portable `.exe` if you don't want to install anything. There are packages for Debian, Ubuntu, Fedora, openSUSE and Arch, an AppImage, and a disk image for macOS. [All files, silent installs and how updates work](docs/install.md)

Want to try what's new before it's released? **[Daleris Nightly](../../releases/tag/nightly)** is built every night, installs beside Daleris as an app of its own and keeps itself up to date. [More about it](docs/install.md#nightly-builds)

Good to know before you start:

- The installers aren't signed by a known publisher, so Windows SmartScreen warns you the first time.
- Windows is the main platform. The Linux version has seen less daily use.
- **I've never tried the macOS version myself**, as I don't have a Mac. It builds and passes all automatic tests on GitHub's Macs, which also install, start and update it. If you use it, please [tell me how it goes](../../issues).

Found a bug? [Open an issue](../../issues) and attach the [log file](docs/install.md#settings-file-and-logs).

## More

- [Building it yourself, and where things are in the code](docs/building.md)
- Daleris is written in Rust with [egui](https://github.com/emilk/egui) and is under the [GNU General Public License v3.0](LICENSE). Some icons are from [Phosphor](https://phosphoricons.com). The licences of everything it's built with are in [the notices](THIRD-PARTY-NOTICES.txt).
