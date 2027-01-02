# Changelog

What changed for people using Daleris, compared with the version before. A release's notes on GitHub are its section here.

## Unreleased

- **Settings > Appearance > Look** is one choice, Windows Explorer or Daleris, and changes nothing but the look. It stays chosen whatever else you set
- Theme and accent colour can be chosen with Explorer's look on Windows too. Who had Explorer's colours goes on following Windows
- The window background is one choice: solid, Mica or see-through
- **Settings > General > Set up Daleris** has buttons that set many settings at once: Windows Explorer, Windows Explorer with everything Daleris can do, Daleris on Mica (Windows 11), and Daleris
- **An introduction** on the first start shows what Daleris can do, step by step, and lets you choose how it looks, with the app itself beside it doing what each step is about. Some steps set things up as well: folders and Win + E on Windows, the browser extension, and the folder for projects where Git is installed. New installs start with "Windows Explorer, enhanced". Skip or Esc ends it at any time, and Settings > General shows it again. Policy: ShowIntroduction
- Windows, on PCs without OpenGL: with Mica or a see-through window, the tab strip is no longer white
- In a list wider than its window, text and column titles end with dots within the row's box, instead of running on past it
- In Daleris's look, a tab under the pointer no longer touches the one in front
- **7-Zip's entries in the right-click menu have icons** that match the rest, without doing anything. One you chose, and one the program brings, goes before them. [How to change them, or use them for other programs](https://github.com/MyDrift-user/daleris/blob/main/docs/menu-icons.md)
- **Icons move, and show what they do**: under the pointer one gets ready, and a click lets it happen, such as the lid of the bin that opens and shuts. One that becomes another, such as play and pause, turns into it. In both looks. Settings > Appearance > Animations turns it off
- **The browser extension is in the [Chrome Web Store](https://chromewebstore.google.com/detail/dngbiojehmgjloocdnkgkanajmhcjhgp)**, and works as soon as it's added: Settings > Downloads > Take over downloads from the browser is on unless you switch it off. Policy: BrowserDownloads
- **A small window for downloads from the browser** says that one is on its way, how far it is and where it goes, and opens it or its folder when it's done, also while Daleris isn't open. Another folder can be chosen at any time, and put away it comes back at the end. Settings > Downloads has it from the start, only at the end, or never. Policy: DownloadWindow
- **Check files** (Windows): Microsoft Defender looks at each download before it's there under its name, and "Open in sandbox" in the right-click menu and the download window opens a file in Windows Sandbox, which can read that file and nothing else of the PC. Settings > Check files switches the sandbox on, and gives it the internet if you want that. Policies: CheckDownloads, SandboxInternet
- The browser extension reaches Daleris from Brave Origin too
- The browser extension recognises GitLab, Forgejo, Gitea and GitHub servers by themselves, so Clone with Daleris is there without adding them, and has its place in the newest Gitea again. What a site signs you in to with the browser's own window stays with the browser
- A repository opens once it's cloned, wherever that was started. Settings > Git > Open after cloning turns it off. Policy: GitOpenClones
- Settings > Git lists github.com, gitlab.com and codeberg.org, which Daleris always knew
- Daleris with Mica lets a little of it through the tab in front too, and the introduction has a switch for that
- The search box has fewer buttons at first: Subfolders and help (?) are off unless you switch them on in Settings > Search, as regular expressions are. Subfolders are searched all the same. Its highlight fits into the box
- Hiding a button of the search box no longer switches off what it's for
- Policies: Look replaces ExplorerColours and ExplorerLines, and WindowBackground replaces ExplorerMica. The old names still count. WindowTransparency now needs WindowBackground at clear
- In Explorer's look, a button whose menu is open has the same transparency as the menu
- **Daleris Nightly**: a build of what's being worked on, made every night something is new. It installs beside Daleris as an app of its own with an orange icon and its own settings, and updates itself to the next nightly build
- Linux and macOS: the preview pane shows the first page of a PDF
- The preview pane stays as wide as you made it, also the next time Daleris starts, and can be made wider than before. In a small window it gives way to the list
- The preview pane shows pictures as wide as the pane and as high as there is room for, instead of small ones with empty space around them. Text uses all of its height too
- The branch of a repository is a button in the ribbon bar now, with the same menu as before, instead of small print in the bottom bar. Settings > Ribbon bar moves or hides it. Who had it switched off doesn't get it
- Open and save dialogs, their fields and their buttons have Daleris's own look throughout
- The buttons for deleting for good are at the right of the dialog, like in every other one
- Chosen files, and switched-on buttons, beside each other join into one shape and part again. An open menu and its button, or a field and its suggestions, are one shape too
- With the system's own title bar, the line under the tabs no longer runs through them
- **Activity beside the search box**: a ring shows what's running, in pieces for several things, and a click shows that and what happened, with pause, stop, undo and try again, for copies of other windows too. Ctrl+Shift+J opens it, and Settings > General > File transfers switches it off. Policy: ActivityButton
- With it on, progress is no longer in the bottom bar
- **Daleris's own look is new**: a tab, its bars and its files are one rounded sheet, with the sidebar and the preview beside it, calm colours, and buttons that belong together
- Tabs, menus, the preview, switches and quick look move to their places. Settings > Appearance > Animations turns that off, and follows the system by default
- Text has the same size and spacing in the light theme as in the dark one, and grey text is easier to read
- A torrent handed over by the browser shows what's in it first, like magnet links do, and only starts once you've chosen
- In a narrow window the preview pane makes room for the list, and comes back when there's enough of it
- "Reset sidebar" keeps the sections you made yourself, with everything pinned in them
- Names with umlauts and accents sort beside the plain letter, so Ärzte comes after Arzt and no longer after Zebra
- Enter on the Cancel button of a question cancels, instead of deleting
- Many tabs get smaller and then scroll, so the window's own buttons always stay in the window
- The right-click menu can be used with the keyboard alone, and what has the keyboard shows a line around it
- After Tab went to a button, the arrow keys still go through the list
- Long messages and labels at the pointer take more lines instead of running out of the window, and stay long enough to be read
- The transfers window fits its buttons in German and Italian too
- What Linux and macOS say about a failure is in German and Italian too
- Pressing Enter without having typed a new name leaves the old one alone, also one that begins or ends with a space
- Saving over a file on a slow server asks first, also when the server takes its time
- The Save dialog adds the ending to names such as "Invoice 28.12.2026", and changes it with the file type
- The folder dialog says when a typed folder isn't there, instead of giving the app another one
- Linux and macOS: the names of files are never run as code by own commands, whatever they contain
- Linux and macOS: `daleris /etc`, `daleris .` and other plain paths open that folder
- Windows: a File Explorer switch that couldn't be set up once no longer turns the others off
- The list follows a folder while something is being written in it, instead of standing still until that's over
- The preview pane shows a file's new content and size after it was saved
- Quick look and the arrow keys stay on their file when something else arrives in the folder
- With large icons, the up and down arrows go up and down, and Page Up and Page Down go by what fits on the screen
- Linux: two files whose names look the same, as they aren't valid text, are selected and deleted one by one
- Linux: a folder that's renamed or moved elsewhere no longer stays on the screen as if nothing had happened
- Scrolling past many photos no longer reads every one of them, large folders give their memory back, and folders with thousands of file types open quickly
- Linux: a network mount whose server is gone no longer makes every drive disappear
- Linux and macOS: a pipe in a folder no longer keeps previews and other folders from opening
- A folder that may not be read says so instead of looking empty
- Daleris does nothing while nothing happens: no helper that wakes up all the time, no programs started every ten seconds, and pages at rest aren't drawn again
- Search leaves out what was just deleted or moved, shows new names, and finds new files right away instead of after ten minutes
- Leaving something out of a search with a minus works for types, sizes and dates too
- "Today" and the other dates in filters and searches begin at midnight where you are
- Deleting or moving everything a search found no longer gives errors for what was in a folder that was found too
- A closed search stops reading the disk and gives its memory back, and sorting many results no longer holds up the window
- Unpacking a damaged tar.gz, tar.xz, tar.bz2 or tar.zst says so, instead of leaving wrong files without a word
- Compressing says when a linked folder, a pipe or something unreadable was left out
- Unpacking that's stopped or fails halfway leaves no broken file behind, and Ctrl+Z also takes back links that came out
- "Keep both" while unpacking never takes a name that another file in the archive needs
- A file from a server that's still open in a program is kept for two weeks after Daleris was closed, so nothing saved in it gets lost
- SFTP also connects when only the second of a server's addresses answers
- Cancel after trying other details for a network place leaves the place working as before
- Linux: connecting to a share opens that one, not another share of the same server
- A file that's being written to, such as a log, can be uploaded by SFTP and FTP
- A server that's off or refuses says so in plain words, in German and Italian too
- Continuing a download after its login ran out no longer deletes what was fetched, nor saves the login page as the file
- A download that needs more room than there is says so before it begins, and one that runs into a full disk stops instead of asking the server again and again
- A download whose drive isn't connected waits and says so, instead of starting over in an empty folder
- A download that was complete isn't fetched again when only its last step was interrupted
- Downloads that a site spreads over mirrors keep their several connections and can be paused and continued
- A torrent taken over from the browser is saved under its own name
- Without a Downloads folder, downloads go to one in the home folder instead of a temporary one
- Linux and macOS: a folder with a line break in its name can no longer write lines of its own into the settings file
- With two windows open, neither writes its older settings over a change made in the other
- "Folders first" chosen for one folder is kept after a restart
- A Group Policy that arrives while Daleris is open no longer deletes the person's own setting and pins, which are back once the policy goes
- When the settings can't be saved, for example on a full disk, Daleris says so and tries again
- What's typed into a field in Settings also counts when the page is changed right after
- Linux: unpinning a folder from the sidebar no longer unpins another one whose name only differs in upper and lower case
- Git: switching branches, pulling or bringing back a stash never overwrites a file that Git ignores. It's named first, so it can be moved or renamed
- Git: the first commit of a new repository can be pushed, and a branch that's gone from the server can be pushed again
- Git: typing a branch's exact name and Enter switches to that one, and the list of branches is always the present one
- Git: a clone that's cut off by a crash or power cut no longer leaves a folder in which every file counts as deleted
- Git: fetching by itself from a server that hangs no longer blocks the branch menu
- Ctrl+Z takes back everything it can. When a name is in use it says which one, and pressing it again goes on with what was left
- "Take it back" in the history only moves what was really moved there, also under a new name. For moves from 0.0.9 and before, where that isn't known, it's no longer offered
- Messages about copying and moving are in the chosen language also when no transfer window is open
- Linux: an update only ever replaces Daleris. Started from inside another program's AppImage, it took that program's file for its own and replaced it
- Windows: updates also install with a window kept ready for Win + E, or while a torrent is shared for good. Both make way once the last window is closed, and a download that's still coming in is finished first. Version 0.0.9 can't do this yet: if either applies to you, install this version by hand once
- Linux: after Daleris updated itself, a window that's still open can start downloads and new windows again
- Two windows opened shortly after each other no longer spoil each other's update and report a wrong checksum
- Looking for updates again no longer turns an update that's already in place or waiting into "Update failed"
- Turning automatic updates off also stops an update that was already waiting for Daleris to close. It can still be installed with "Install update"
- A file that's saved while it's being moved to another drive stays where it is, with its change
- Linux and macOS: deleting something that may not be deleted says so and leaves it whole, instead of emptying it into the Trash first
- Stopping a copy only takes away its own half file, and a copy that's cut off never stands there under the real name of a file it was to replace
- Linux and macOS: a private folder stays private when it's copied or moved to another drive, and a moved folder keeps its date
- Linux and macOS: pipes, sockets and devices are named as such instead of stopping the copy for ever
- Files that couldn't be deleted or replaced are as read-only as before
- A copy goes on when its window can't be opened

## 0.0.9

The largest update so far. In short:

- **Copying** is several times as fast, runs in a window of its own, can be paused, and Ctrl+Z takes it back
- **Space** shows pictures, PDFs, films, music, archives and, with Office on the PC, Word and Excel files, without opening a program
- **A download manager** with several connections, a speed limit and torrents, and a **browser extension** that hands downloads over
- **Git**: marks on changed files, branches, stashes, and cloning with one click from GitHub, GitLab, Forgejo or Gitea
- **Archives** open like folders, and **SFTP, FTP and WebDAV servers** too
- **Two folders side by side**, closed tabs that come back, a shelf to collect files on, renaming many at once, finding duplicates, and a history to undo things from days later
- **Search** also looks inside files, and searches can be saved
- **Your own look**: a see-through window, two new icon packs, icons for known folders, and the right-click menu, ribbon bar, sidebar and every key as you want them. [Icons for 7-Zip's entries](https://github.com/MyDrift-user/daleris/blob/main/docs/7-zip-icons.md) are ready to copy

The new [README](https://github.com/MyDrift-user/daleris#readme) shows most of it in pictures. All of it, one by one:

- A photo that has just been copied into a folder shows its picture, not only an icon
- A file that was just moved, copied or saved isn't grey with a pencil for seconds any more. Only one that really keeps growing is
- Settings, Downloads and the other pages let a see-through window show in every button, field, list and switch
- Menus over a see-through window match it, and what's behind them is blurred for real: Settings > Appearance > Menus > Same as the window
- The lists under the address bar and the search box, the filter and every other small window are as see-through as the menus
- The bottom bar shows every copy, move and delete from the start, also those that are over at once
- The badges for what a file is about show with large icons only, unless you choose otherwise under Settings > Icons
- The logo sits in the middle between the window's edge and the first tab
- Windows 11: Mica shows through the address bar and the search box too, as in File Explorer
- What's selected can be dragged by all of its row, not only by the name
- The window's background is solid, Mica or see-through, clear or as frosted glass: Settings > Appearance > Window background. Frosted glass needs Windows 11, macOS or KDE; other Linux desktops have a setting of their own for it
- All menus are alike: the same rows, arrows and icons in two colours, also in the sidebar, the search help and the file dialog
- The field for a new name is as high as its row and as wide as the name. It grows while you type, past the column in a list and over more lines under large icons
- While something is dragged, a section's title in the sidebar only lights up for folders that can be pinned there, and it says so
- Settings > Keyboard shortcuts: a cross on each key takes it away, and the arrow at the end of the row brings the usual ones back
- Linux and macOS can look like Windows Explorer too, in one click under Settings > Appearance: its colours, lines and row height, light or dark. Light has a stronger blue where the system names no accent colour
- Menus can be seen through, as much and as milky as you like: Settings > Appearance > Menus
- The same icons on Windows, Linux and macOS, also in the title bar, on the tabs of Settings and Downloads and with the commands in one colour
- Ribbon bar: commands of one's own as buttons that run in the open folder, each with an icon, and as many dividers as you like
- Settings > Keyboard shortcuts lists every command with its keys. Click a key to press another one, or + for a second, and the button beside it brings the usual ones back. A key another command has can be taken over from there, so none ever does two things. Tooltips and menus show the keys you chose. The settings file has a line for each command you changed, and the KeyboardShortcuts policy sets them for many PCs
- More of File Explorer's keys work: Ctrl+E for the search, F4 for the address bar, Ctrl+R to refresh, Ctrl+D to delete, Ctrl+Shift+C to copy the path, Ctrl+Insert and Shift+Insert to copy and paste, Ctrl+F4 to close a tab, Ctrl+Shift+2 and Ctrl+Shift+6 for large icons and details, F11 for the largest window, and the menu key for the right-click menu
- Linux and macOS: the icons are Daleris's own everywhere, also in one colour, and the buttons beside the tabs line up with them under the system's title bar
- There's always a way to Settings to click on: the settings button is there unless the logo and name stand in for it
- The field for a new name sits right on its row
- Right-click menu: an icon of one's own for every item, also those of Windows and of apps and what's in their submenus, and one for a new command while it's written
- Sharper icons in "Share with", the apps' own at the size they're drawn
- What Windows's "New" menu makes is named right away, as a new folder of Daleris's
- The ribbon bar's "New" has what Windows's menu has, also what an app added that was just installed
- Large icons: an item is renamed in its place
- Selected text is on the accent colour, in white or black
- "Delete permanently" isn't in the right-click menu until it's put there. Shift+Del stays
- The pages in Settings, "Pin", "Find duplicates" and the branches have icons in two colours like the other commands, and the arrow of "Refresh" sits on its circle
- Large icons: names go to the next line between words, not in the middle of one
- Space shows an item at once with what's in it, without an empty window for a moment
- With File Explorer's look, the lines beside the sidebar and the preview pane and around the ribbon bar are as faint and thin as there
- Settings > About & updates has "Factory settings", which sets everything back to how it is after installing. It asks first, and keeps the settings from before in a file. The FactoryReset policy takes the button away, as does `factory_reset=0` in the settings file
- Your own commands and groups in the right-click menu can have an icon of their own: one of Daleris's, or an SVG from a file or pasted as text. "Copy prompt" gives you a text that asks an AI for one that matches, with the name filled in. An SVG in black and blue takes on the colours of the theme, any other keeps its own. It's kept in the settings file itself, and the ContextMenuIcons policy sets it for many PCs
- Windows: the icons of files, folders and apps have clean edges. They had a bright, ragged one, most visible on small ones as in "Open with"
- The right-click menu can be divided and grouped as you like. In Settings > Right-click menu the dividers are moved and removed like items, and "Add" has new ones to drag in, and groups: submenus with a name of your own, such as "Rotate", that you drag items into. A group can be renamed, hidden, put into "Show more options" or taken apart again, and "Show more options" can be moved too. A menu nobody has changed stays as it was, and "Reset this menu" brings that back. Policies: ContextMenuOrder takes dividers, and ContextMenuGroups is new
- Settings > Right-click menu: a change to one menu, such as a folder's, no longer moves the items that only another one has to its end
- Windows: folders no longer stand on a black square in the large icons, as they can in File Explorer too
- A right-click menu that's higher than the window scrolls. Its last lines couldn't be reached
- Windows: the classic menu opens in the place of the menu it was chosen in, and at the selected item with Shift+F10. It was wherever the pointer happened to be
- The three dots in the ribbon bar open Daleris's own menu for the folder, right below the bar. Windows's classic one is in there under "Show more options"
- Downloads have their button in the title bar beside the one for Settings, as both open a page. Settings > Appearance > Title bar hides it, as does the TitleBarDownloadsButton policy, and Settings > Ribbon bar has one for the ribbon bar too
- What lights up under the pointer in the ribbon bar is nearly as high as the bar, for buttons with a word too
- Windows: "Share with" in the right-click menu of files has the apps to share them with, as in File Explorer, and Share opens Windows's window for sharing. It did nothing before
- The menus of the ribbon bar all open right below the bar, at the same distance, and the lines of the View menu have icons
- The icons in the ribbon bar and the menus are drawn as in File Explorer: dark lines with one part in the accent colour, every one of them, where before a few were all in colour and the others all grey. The switch for it is the same, in Settings > Ribbon bar and Settings > Right-click menu
- Windows: apps in "Open with" have the icon File Explorer shows for them, not one on a blue tile
- A submenu that's wider than the room beside the menu, such as 7-Zip's with a long file name, is as wide as fits and no longer lies over the menu it belongs to
- "Compress to" in the right-click menu makes a ZIP, 7z or TAR file at once, and "More options…" asks for the name, the folder, the format, also TAR.GZ, TAR.XZ, TAR.ZST and TAR.BZ2, how strongly it's compressed, and a password for ZIP and 7z. In a 7z with a password the names are locked too. All of it uses every processor core, can be paused, stopped and undone, and the new file is selected when it's done, unless you've selected something else meanwhile. If you've hidden or moved "Compress to ZIP", the new entry stays so
- The preview pane's button is the last one in the ribbon bar, over the pane it opens. An order you made yourself stays
- Stashes, each with its branch. The menu of the branch in the bottom bar has "Stash changes…" when something has changed, with a name if you like, and new files go too. Above the branches are the stashes of this branch, the latest first, and a step further those of other branches, also of ones that are gone, and those made in a terminal or another program. A click shows the files in one, with Bring back, Apply, which keeps it, and Delete. When a switch would lose changes, the card has "Stash and switch", and "Take them along" when they fit onto the other branch, and for a pull "Stash, pull, bring back". A small sign beside the branch says that it has stashes. A stash is only removed once all of it is back: with a conflict, or where a file is there already, it stays, and you're told which files it's about. On Windows, a switch, a pull or a stash that would need a file another program has open is not begun, and says which file it is. Settings > Git > "Changes stay with their branch", off to begin with, stashes what's changed when you leave a branch and brings it back when you return. Policy: GitChangesStay
- Repositories can be cloned: put a repository's address in the address bar, or switch on "Clone repository…" for the right-click menu of a folder's empty space in Settings > Right-click menu, or its button in Settings > Ribbon bar. Its progress is in the bottom bar, where it can be stopped, and one that's stopped or fails leaves nothing behind. A click on the branch in the bottom bar now lists all branches, here and on the server, to find, switch to or make a new one, and has Fetch, Pull and Push. Nothing gets lost: a switch that would overwrite changes isn't made, a pull only goes forward and a push never overwrites. Signing in is left to Git, with Git Credential Manager or your SSH key as in a terminal. A repository can't run anything on the way, and the names of its files are looked at before any is written. Cloning needs Git 2.39 or newer. The browser extension can ask for a repository too. Settings > Git can sort clones by server and owner, and fetch by itself, both off to begin with. Policies: GitProjectsSorted and GitFetch
- The browser extension has "Clone with Daleris" on GitHub, GitLab, Forgejo and Gitea, in the menu with the clone address and "Download ZIP". One click clones the repository, and when you have a copy already it's "Open in Daleris" instead. The extension's button and the page's right-click menu have it too, with "Open my copy" on the page of a file or folder. It works on the servers in Settings > Git as well, and on any other the extension's button has "This is a Git server"
- The offer to search a network folder with its subfolders this once is on one line with the rest of the bottom bar, which it made taller
- Git in the folders of a repository, when git is installed. Files and folders have a small mark when they're changed, new, staged, renamed or in conflict, ignored ones are faint, and pointing at the icon says it in words. The bottom bar has the branch, how far it's ahead and behind, and a merge or rebase that isn't finished. The filter panel shows changed files only or hides ignored ones, and the Details view can have each item's last commit, who made it and when. "Open on GitHub", GitLab, Forgejo or the web and "Copy link" in the right-click menu lead to exactly that file. A repository whose settings would run programs shows nothing until you've seen which ones and said yes. Settings > Git has a switch for each, your name and email in commits, and which kind of server is which. Policies: ShowGit, GitMarks, GitBranch, GitHideIgnored, GitNetwork, GitColumnMessage, GitColumnAuthor, GitColumnDate, GitProjectsFolder and GitServers
- Linux: closing Daleris while a film is open no longer ends in a crash now and then
- Ctrl+Shift+T opens the last closed tab again, as in browsers: where it was, with its Back and Forward, and the ones closed before it after that. Another tab with the same folder is now Ctrl+Shift+K, or still Shift with the + button
- The search finds words inside files. Write `content:word` or `content:"two words"`, together with anything else (`ext:rs content:"fn main"`, `-content:draft`), or switch on the page sign in the search box and every word is looked for in names and in the text. In text files of any type and encoding, Word, Excel, PowerPoint and OpenDocument files, and PDFs up to 64 MB. The results show the line it's in. No index of what's in your files is kept, and files that are only in the cloud are never downloaded for it. Settings > Search has the switch and its button. Policies: SearchInsideFiles and SearchHideInsideFiles
- A shelf: a strip above the bottom bar for files and folders from several places, to copy or move them together somewhere else later. Drag them there or onto its button in the ribbon bar, or choose "Put on shelf" in the right-click menu. All windows share it, it's still there after a restart, and what you rename or move meanwhile stays on it. `F7` opens it and goes to it, `Shift+F7` puts what's selected on it
- "Find duplicates" in the right-click menu of folders lists the files in them that are the same, whatever they're called, with what frees the most at the top. Tick what goes, or keep the newest, the oldest or the ones in one folder. They go to the Recycle Bin or Trash, Ctrl+Z brings them back, and one copy always stays. There's a button for it too, in Settings > Ribbon bar
- Searches can be saved, with the button in the search box or Ctrl+S: the text, where it looks, the search box's switches and the filter. They stand in the sidebar under Searches, where a click runs one afresh. And the address bar and the search box have a list under them of where you were and what you looked for lately, the address bar also with the folders that complete what's typed (Tab takes one). It's narrowed as you type, stays on this PC, never holds a password, and is switched off or cleared in Settings > History. Policy: RememberRecent
- Folders on SFTP, FTP and WebDAV servers, the last also of Nextcloud and ownCloud, open in Daleris on Windows, Linux and macOS, with nothing else to install. Right-click Network in the sidebar and choose "Add a network place", or type an address such as `sftp://me@server/folder` in the address bar. Copy to and from them, or from one to another, with progress, questions and pause as everywhere, and open a file, change it and put it back, without ever writing over what somebody else changed meanwhile. Servers and certificates Daleris hasn't seen are asked about with their fingerprint, and passwords are kept in the system's own store
- Showing others your activity on network shares, and the button for regular expressions in the search box, are off until you switch them on, in Settings > General and Settings > Search. A Daleris that has been used before keeps what it has
- "Check for updates" says so when there's nothing newer
- Menus are as wide as what's in them. Some were far wider
- Previews of pictures, films and documents have a shadow, as in File Explorer, and a thin edge, so a white one on a white window no longer looks like nothing's there
- Windows: with another icon pack, personal folders, This PC and drives can keep Windows's icons, so the pack is only for your files and folders. And files can keep the icon they bring themselves, as programs and shortcuts do, or also the one an installed app has for them. In Settings > Icons, both off to begin with
- A browser extension for Chrome, Edge, Brave, Chromium, Vivaldi and Firefox hands downloads over to Daleris, with your sign-in to the site. It's among the downloads of this release, one for Chromium browsers and one for Firefox, and switched on in Settings > Downloads
- Windows: the right-click menu opens at once. It waited for every app that adds something to it, up to a second and a half; now it shows what they added the last time, and what they add now takes its place
- The right-click menu is laid out as in File Explorer: cut, copy, rename, share and delete with their names at the top, "Open" with the icon of the app that opens the file, an icon for every item, and three groups instead of a line after every other item
- Lists to choose from light up over their whole width
- Settings: one that another setting decides about shows what's in force while it's greyed out, and its tooltip says which settings decide and what they're set to. The choice made for it stays, and counts again afterwards
- Ctrl with the mouse wheel over the files, or two fingers on a touchpad, makes them larger or smaller, from 60 to 300 %. Only the files, not the rest of the window. The list and the large icons each keep their own zoom, which is in Settings > Files & folders too, and in the ZoomDetails and ZoomLargeIcons policies. The bottom bar has a slider for it while it isn't 100 %, and for a moment after each zoom, with a button back to 100 %
- The search box finds settings while Settings is open, by their name and what they say about themselves, and goes to the one chosen. It did nothing there before
- Icons and the words beside them are on the same middle everywhere, whatever font the system uses. With Windows's own, words sat a pixel low. The settings button in the title bar is as large as the window's buttons beside it, on one line with them, and on Windows they're exactly where File Explorer has them. The signs in them are crisp, and grey while another window is in front
- Windows: your Home folder has File Explorer's Home icon, the house
- Linux: the title bar has the window buttons the desktop gives its other windows, on the side it has them. On a tiling desktop such as Hyprland that's often only Close. Settings > Appearance > Window buttons sets all, only Close or none, as does the WindowButtons policy
- Settings has a new order, and pictures of what each choice does: Basics (General, Appearance, Icons), Files (Files & folders, Search, Windows Explorer) and Layout (the sidebar, the ribbon bar and the right-click menu). The title bar, a few files and the search box are shown as the switches under them have it, small windows stand for the themes and looks, and each icon pack shows its icons. The page has the window to itself, without the sidebar
- Settings > History: what was renamed, copied, moved, compressed, deleted and made in Daleris, what other programs saved through its file dialog, and the files in Downloads with the site they're from. By day, with search and filters. A click shows the item in its folder, and renames, moves and deletes to the Recycle Bin can be taken back from there, also days later. It stays on this PC, for 90 days unless set otherwise, and can be cleared or switched off. Policies: KeepHistory and HistoryDays
- Downloads: a tab of its own with every download, opened with Ctrl+J, the button in the ribbon bar or a click on their progress in the bottom bar. Add one or many addresses, or paste them there, and say where to, what to call it and which checksum it has to have. Pause, go on, try again, find and open what's there, by name, site and state. Settings > Downloads has the folder, folders by type, how many at the same time, the connections for each file and a speed limit. Policies: DownloadsFolder, DownloadsByType, DownloadsAtOnce, DownloadsConnections and DownloadsLimit
- Torrents, in the same list as other downloads: magnet links and .torrent files, from this PC or a website. What's in one is shown first, to choose the files wanted. They go on after a pause, a restart or a crash, and keep to the speed limit together with the rest. Their names can't lead out of the folder, and private ones are only told to their tracker. Settings > Downloads has how long a finished one is shared (not at all unless you say so), an upload limit, a port in the router and, on Windows and Linux, opening magnet links and .torrent files with Daleris, all off to begin with. Policies: TorrentsShare, TorrentsUploadLimit, TorrentsOpenPort, TorrentsOpenLinks, and DisableTorrents to switch them off altogether
- Settings: the sidebar, the ribbon bar and the right-click menu are shown as they are, and dragged into shape. What's picked up follows the pointer, the rest makes room for it, and what goes to "Not shown" is hidden until it's dragged back. Pinned folders go from one section of the sidebar to another that way too. It all works from the keyboard as well: Ctrl with the arrow keys moves an item, Delete hides it
- Linux and macOS: Settings > Right-click menu shows the menu. It said that no sample file was found
- A new logo: a folder in the yellow everyone knows, at full tempo. Settings > Appearance > App icon has a second one, a folder with two tabs, for the title bar, the taskbar and your own shortcuts. The AppIcon policy sets it too
- The window only draws and listens: renaming, new items, properties, the right-click menu, big folders' sorting, settings and everything else that can take a moment happen beside it, so nothing holds it up any more
- Two panes: two folders side by side, with the button in the ribbon bar or F6, which then goes from one to the other. Drag files across, or use "Copy to" and "Move to" in the right-click menu. Windows open that way again next time. The TwoPanes policy sets it
- Space shows the selected item large: a picture, a text, a PDF, what's in a folder or an archive, and films and music, which it plays. The arrow keys go on through the list, Enter opens it, Space or Esc closes it
- PDFs there have all their pages, with zoom, search (Ctrl+F), text to select and copy, and a password where one is needed. Nothing has to be installed for it
- Films and music there have play and pause (also with a click on the picture or Ctrl+Space), a place to go to (Ctrl+Left and Ctrl+Right for five seconds) and a volume. They play what Windows and macOS can play; Linux needs mpv's library (libmpv)
- Windows: other files show there what Explorer's preview pane shows for them, with the previews that Office, Outlook, CAD and other programs install. As in Explorer, files from the internet only go to previews that Windows trusts with them
- Archives open like folders: ZIP, 7z, RAR and tar (also .tar.gz, .tar.bz2, .tar.xz and .tar.zst). Look around in them, preview and open files, search, and copy or drag things out with the same progress, questions and Ctrl+Z as any copy. Ones with a password ask for it. Files that came from the internet stay marked as such when they're taken out, and nothing in an archive can write outside the folder it's extracted to. Settings > General > "Open archives like folders" turns it off, as does the OpenArchives policy
- "Extract to" and "Compress to ZIP" in the right-click menu, both on all processor cores for ZIP files
- This PC has an icon of its own in Objects, Sheets and Phosphor, and `thispc.png` sets it in your own pack. TextPack files (.textpack, .textbundle) have one too
- A file type nobody knows gets the icon of what its ending says: a .gamepack is shown as a package, a .shopbackup as a backup, a .mapproject as a project
- Folders get their icon by a word in their name too: whatever-cache, my-app-logs, Projektdokumente. Files keep the icon of their type and get a small badge for what they're about, such as log-2026-10-12.txt, Stromrechnung.pdf or invoice 0042.docx. English, German and Italian words are known. Settings > Icons hides the badges on the item that's selected or pointed at, or everywhere, as does the TopicBadges policy
- Windows: with the Windows icons, files whose type Windows doesn't know can have their icon from Objects, Sheets or Phosphor instead of the blank page. In Settings > Icons, off to begin with, or with the IconGaps policy
- Windows: with the Windows icons, folders with a well-known name can have their icon from Objects, Sheets or Phosphor. In Settings > Icons, off to begin with, or with the FolderIconsWindows policy
- Names in Chinese, Japanese, Korean, Hindi, Thai and other scripts are shown instead of boxes, with the system's own fonts
- Windows: pasting many thousands of files no longer stops the window for seconds
- Windows: runs on PCs whose graphics driver has no OpenGL too, such as many virtual machines and remote desktops. It draws with Direct3D there, and without any driver on the processor. It just didn't start before
- THIRD-PARTY-NOTICES.txt has the licences of all libraries, not only of the icons
- Enter opens at once. It asked the disk about each item first
- Rename many items at once: select them and press F2. A new name with their own name, a number or the date in it, find and replace (also with regular expressions), upper and lower case, and every new name shown before anything happens. Ctrl+Z takes it all back
- A renamed file no longer shows for a moment as if somebody were writing it
- A window at rest uses next to no processor time, and a click is answered up to a frame sooner
- Large folders open faster
- Windows: with "Keep a window ready for Win + E" on, starting Daleris from Start, the taskbar or another program and Ctrl+N show that window at once too
- Icons of the commands other programs add to the right-click menu no longer go missing at random
- The Recycle Bin takes no time any more, also for folders with many thousands of files, on the PC's drives, USB disks and sticks that have one. Where there's none, Daleris asks in its own window and deletes with its own engine
- On a share whose server keeps deleted files, as Synology (`#recycle`), QNAP (`@Recycle`) and Samba (`.recycle`) can, Daleris says so, and Ctrl+Z gets them back from there
- Linux: each drive's own Trash is used, as freedesktop.org describes it, without copying anything to the home folder
- Delete, Cut, Copy and Paste in Windows's own menu are done by Daleris too, with its speed, its progress and Ctrl+Z
- An eject button at the right of USB sticks, memory cards, disc drives and USB disks, in the sidebar and on This PC, and in their right-click menus. It says so when something on the drive is still open
- Windows: Shift+Delete deletes for good, after asking, as in Explorer. It cut the files instead
- Windows: Ctrl+V always pastes. A quick press was sometimes missed when files were on the clipboard, mostly on a busy PC
- A search started in a folder that's left out of search, such as C:\Windows, or in one below it, looks there. It found nothing before
- Two new icon packs in place of the Daleris one. In Objects every type is the thing it stands for: a clapperboard, a record, a zipped pouch, a parcel. In Sheets every file is the same sheet of paper, with its colour in the folded corner and what's in it on the page. Both know over 700 file types and hundreds of files by their name, such as AGENTS.md, CLAUDE.md, vite.config.ts, docker-compose.yml or desktop.ini, and have simpler drawings for the small sizes in lists
- Folders with a well-known name have an icon of their own: AppData with Roaming, Local and LocalLow, .git, .github, .claude, node_modules and many more for developers, and Games, Templates, Invoices, School and the like, in English, German and Italian. A switch in Settings > Icons turns them off, and so does the FolderIcons policy
- Icons are drawn at exactly the size they're shown, so they're no longer slightly blurred in lists
- Settings > General: "No tabs", off by default. Every folder opens in a window of its own, and the title bar shows the folder's name. Turning it on moves the open tabs to windows; Settings opens in the window it's called from, and Back leaves it. The NoTabs policy sets it too
- Copy, move and delete work on many files at once, as many as the drives can keep busy, and start right away instead of counting first. On a test PC with Windows's virus scanner on, 20,000 small files took 5.8 seconds, and 44.4 with File Explorer. Hard disks, USB sticks and cards still get little at once
- Settings > General > File transfers: their window comes up floating as before, in a corner of the screen, or not at all unless something needs an answer. The bottom bar of every Daleris window shows how far all of them are, whichever window started them and also when that one is closed; a click brings their window up. The bar can be switched off. Policies: TransferWindow and TransferStatusBar
- File transfers have a window and a program of their own: closing Daleris, or a crash in it, no longer stops a copy halfway. The window comes up when one takes longer than a moment, shows the speed over the whole way, and closes by itself; closing it only puts it away. The taskbar button shows the progress, and the status bar has it too
- Pause and continue a transfer. One that was stopped offers to take back what it did
- Ctrl+Z takes back the last copy, move, rename or delete to the Recycle Bin. It never replaces anything and never deletes a copy that was changed since or whose original is gone
- A name that's taken or a file that can't be copied no longer holds up the rest. Taken names are asked about while the others go on, with "Only if newer" as a new answer, and everything that failed is asked about once, at the end, with the program that has the file open
- Moving something that can't be deleted where it is, because it's open or needs other rights, says so before anything is copied
- The time left counts files as well as bytes, so it's right for many small files too
- Windows: the window for file transfers always goes when they're done. An empty one could stay behind
- The PC doesn't go to sleep while files are on their way
- The window no longer stands still for seconds while the disk is busy: settings are saved in the background
- Search reads hard disks one folder at a time, as it was meant to. It took every disk for an SSD
- Linux: copies on Btrfs and XFS take no time and no space, and a file server copies on its own side where it can

## 0.0.8

- Settings > Windows Explorer: "Keep a window ready for Win + E" shows off and greyed out while both Win + E switches are off, instead of on and greyed out
- Win + E brings Daleris to the front with the keyboard every time, also with another app in front, on a busy PC, after File Explorer restarts and with Startline running. Before, the window often opened behind the app in front, and a few seconds later the next window kept ready took the keyboard away out of sight
- Win + E keeps working when Windows had to skip or drop the keyboard hook (a busy or sleeping PC): the hook has a thread of its own and comes back by itself within a few seconds. Pressing it again while a window is still starting doesn't start more
- The window kept ready opens on the screen the pointer is on, and a ready window that stopped responding is replaced by a new one instead of leaving Win + E with nothing
- With DALERIS_LOG set, win-e-hook.log says for each press how it went and how long it took
- Copy and move: replacing a file no longer empties it first, so a failed or stopped copy leaves the old one; copying a file onto itself through a link, replacing through a link, or renaming onto a name in use no longer lose data; a move only removes the original once the copy is on disk
- Names that aren't valid Unicode can be opened, copied, renamed and deleted on Linux, and in long paths on Windows
- Linux and macOS: dragging from another drive copies instead of moving
- The file dialog DLL never shows a second dialog after an app's own error, frees what it made on every path, and can't crash the app it's loaded in on a bad pointer or a panic
- Updates: the installer is checked again right before it runs, a stalled download times out, and on Linux the package is checked as root after the password prompt
- The settings file is written safely with a .bak kept; a damaged one is set aside and the .bak used. The log rotates while running and leaves out full paths unless DALERIS_LOG=debug
- Settings pages fit the window from its smallest size up

## 0.0.7

- A mouse's side buttons go back and forward, also when mouse software such as Logitech's sends them as Back and Forward commands, and so do a keyboard's Back and Forward keys
- Dragging from empty space in the list draws a rectangle that selects what it touches, scrolling the list when pulled past its edge. In the details view a drag starts it anywhere on a row but its name and icon, which still pick the item up, as in Explorer. Ctrl keeps what was selected
- Clicking the name of the selected item again renames it, as in Explorer, once the time for a double-click is over. Double-clicks follow Windows's double-click speed
- This PC only shows the sections that have something in them. Connecting a network drive is in its right-click menu, as in Explorer
- The ribbon bar's commands have Explorer's colours: New, Cut and Copy blue, Paste amber, Rename green, Delete red. A switch on the Ribbon bar page, and the RibbonColours policy, turn it off
- Files copied in TeamViewer, AnyDesk, Remote Desktop, mail apps, archive managers or the inside of a zip paste into Daleris, and can be dropped on it: Windows copies them, with its own progress, as Explorer does. A paste that finds nothing it can use writes what the clipboard held to the log
- Win + E opens Daleris on the first press every time: a press is no longer taken for a held key after a release of Win the hook missed, and the hook no longer reads the disk while the key waits, which could make Windows skip it
- With "Open folders in Daleris" on, a phone or camera plugged in opens in Daleris instead of File Explorer
- Linux: only drives a person would call drives show, as in GNOME's Files: the system's own mounts and files mounted over others, as containers, snaps and Flatpak make them, stay out. A drive whose size can't be read says so instead of looking at it forever
- Windows: the window draws in step with the vertical blank of the screen it's on instead of OpenGL's swap interval, so it keeps up with 144 and 240 Hz screens, also when another screen runs at 60. Where that can't be had it waits for the desktop compositor. With DALERIS_LOG=debug the log says which, and how many frames it drew
- Win + E shows a window at once: a copy of Daleris waits out of sight from sign-in with its window ready, and the next one takes its place after each Win + E. On by default while a Win + E switch is on, with its own switch and the ExplorerReadyWindow policy. It survives Explorer restarting and goes away when it's no longer wanted, Daleris is updated or uninstalled
- Windows and file dialogs open inside the work area of their screen: a dialog centred over the app that asked for it, a window of its own where the pointer is, smaller where the screen is small
- Settings show a short name and a switch for each setting, with what it does in its tooltip. What a policy fixes has a lock, and a switch that's on but not working a warning icon, each saying why when pointed at
- If the window kept ready for Win + E was ended, the next Win + E starts one again
- With DALERIS_LOG set, the Win + E hook writes what it decided for each press to win-e-hook.log
- Open and Save dialogs use Daleris in browsers too (Edge's and Chrome's uploads open their dialogs outside the sandbox) and in Store desktop apps such as Notepad. Only apps running as administrator or in a sandbox keep Windows's own, which the DLL now tells by the process itself instead of a list of browsers

## 0.0.6

- Network drives are left alone unless asked: subfolders aren't searched and folder sizes aren't counted there by default, each with a switch and a policy, and the status bar offers a search of the subfolders once
- Searches and folder sizes read gently: low disk priority, one folder at a time on hard disks, USB drives and servers, and at most 20 folders a second on servers
- Files can be dragged out of Daleris onto the desktop, Explorer and other apps, such as a browser's upload area or a mail, also onto windows in front of Daleris and onto the taskbar to switch apps
- Text copied from the address bar or search box reaches the Windows clipboard, and both have a right-click menu with Cut, Copy, Paste and Select all
- The Win + E hook never keeps back a plain E any more, also after Win was released on the lock screen or a UAC prompt
- Win + E starts Daleris directly, one program start fewer
- A closed window leaves the screen at once, before Daleris saves and the graphics driver lets go
- Dragging the window is as smooth as Windows makes it, whatever folder it shows: nothing is drawn again while it moves
- New drives and USB sticks show up within a quarter of a second, also while mapped network drives are slow to answer, and a stick Windows is still mounting gets its name and size as soon as it can be read
- "Keep folders above files" applies to every folder that wasn't switched in its own Sort menu, also ones sorted some other way before
- Typing a name in the list scrolls to the item it selects, however far down it is
- Folders with many items draw faster: who you are on the network is looked up once instead of for every row
- The status of "Open and Save dialogs use Daleris" says that browsers and other sandboxed apps keep Windows's own dialog
- The filter panel only offers extensions of items the list can show
- A disconnected drive is named by its own letter, and a disconnected share by its name, instead of "Drive ?:"
- No middle dots or arrow characters anywhere in the window
- Phones and cameras connected by USB show up in the sidebar and This PC as they're connected, and open like folders: their storages, folders and files with Windows's icons, sizes and dates, read without holding up the window. Files are copied to and from them by dragging or copy and paste, and deleted, renamed and opened there, with Windows's own progress

## 0.0.5

### Looks
- Explorer's look, on by default on Windows: compact rows, Mica behind the tab bar and address bar on Windows 11, and the Windows icons drawn as sharp as Explorer's
- Explorer's look is a preset you apply in Settings, setting each of its parts, which stay settings and policies of their own
- The theme follows Windows's light or dark mode by default
- The logo and name in the title bar can be the settings button, with Settings as their tab
- Right-clicking the title bar gives Windows's window menu

### Languages
- German and Italian, complete, beside English
- Follows the language Windows is shown in, or chosen in Settings, or set by policy
- Numbers and dates written the way each language writes them
- One MSI in all three languages, following Windows's language, and policy templates in all three

### Files
- Copy, move and delete run in Daleris's own window, with a progress card, speed and time left
- Items on their way show a progress ring, a badge and a tooltip in the list
- Who has a file open shows next to it: programs on this PC, Office and LibreOffice lock files, and other people's Daleris on network shares
- Drag and drop onto folders, tabs, the sidebar and any part of the path, showing beforehand whether it can go there, needs administrator rights, or can't, and why
- Drag tabs to reorder them, into a window of their own, or into another window
- "Open in new window", and starting Daleris again opens a new window (or a new tab, as a setting)
- The New menu offers what Explorer's does

### Tabs and search
- Choose where a new tab opens: This PC by default, Home, a folder, or the same folder; Shift with + or Ctrl+Shift+T always opens the same folder
- Choose what search never finds: everything listed except cloud folders is left out by default
- "Search subfolders too" is one setting, shared by Settings and the search box
- The search box's subfolders, regular expression and help buttons can be hidden
- Dotfiles and dotfolders are hidden by default on Windows

### Drives and network
- Drives appear and disappear as they're connected, with an optional tab for each new one
- Unlock a BitLocker drive from Daleris
- Map a network drive from the Network section's right-click menu
- A network sign-in that fails says what's wrong, with Sign in and Saved passwords buttons
- Icons Windows is slow to give arrive late instead of never

### Administration
- Policies for the sidebar's pins and order, the right-click menu and custom commands, the language, new tabs and the search box's buttons
- Policy templates moved to the PolicyDefinitions folder

## 0.0.4

- Windows Explorer integration, every part off by default and covered by policy: open folders in Daleris, Win + E, select the file on "Show in folder", new folders as tabs, Daleris for apps' Open and Save dialogs, and Ctrl + G in Windows's own dialogs. Uninstalling restores Windows's defaults
- A network path that doesn't answer never holds up the window: such folders get their own page with Cancel and Retry, and unavailable drives come back by themselves
- A Sort menu with Folders first as its own switch, a sort remembered per folder, and Downloads newest first
- A filter panel for kind, extension, date, size and name
- Dotfiles can be hidden

## 0.0.3

- Version, information and updates have their own settings page

## 0.0.2

- Updates from GitHub releases, on by default: checked at start and every 6 hours, installed the way Daleris was installed, and only when signed with Daleris's key. The AutomaticUpdates policy turns them off
- The MSI and setup.exe install for one account or the whole PC, with a setup wizard
- Icons for hundreds of file types, with outlines that tell them apart, and Daleris and Phosphor as separate icon packs
- No redrawing while idle
- Shortcuts keep their icon after an update

## 0.0.1

- The first release: tabs, list and large icon views, an editable address bar, the preview pane, folder sizes, cut, copy, paste, rename and delete
- Fast search with a query language: wildcards, exclusions, type, size, date and regular expressions
- Cloud folders in the sidebar, with Always keep on this device and Free up space on Windows
- The real Windows icons, thumbnails and right-click menu, with custom commands
- Dark and light themes, accent colours, icon packs and a rearrangeable sidebar and ribbon bar
- Group Policy templates in English and German
- Installers for Windows, Linux and macOS
