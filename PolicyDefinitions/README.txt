Daleris: policies for administrators

Windows uses Group Policy (GPO and GPP); Linux and macOS use a file, see the end of this guide.
Daleris reads its policies when it starts and every 30 seconds while it runs, so a change
reaches open windows without a restart.

FIXED SETTINGS (people cannot change them, the app grays them out with a lock)
  HKLM\SOFTWARE\Policies\Daleris       checked first
  HKCU\SOFTWARE\Policies\Daleris       used for anything the machine key leaves open

DEFAULT SETTINGS (apply until a person picks their own value, and can always be changed)
  HKLM\SOFTWARE\Policies\Daleris\Recommended
  HKCU\SOFTWARE\Policies\Daleris\Recommended
  HKLM\SOFTWARE\Daleris\Defaults
  HKCU\SOFTWARE\Daleris\Defaults
  The first one holding a value wins. A person's own choice stays when a default changes later.

USING GPO
  1. Copy Daleris.admx to \\<domain>\SYSVOL\<domain>\Policies\PolicyDefinitions
     (or C:\Windows\PolicyDefinitions on a single machine).
  2. Copy the en-US, de-DE and it-IT folders next to it, keeping their Daleris.adml files inside.
  3. Find "Daleris" under Administrative Templates, for computers and for users.
     "Fixed settings" and "Default settings" hold the same list.

USING GPP (Group Policy Preferences)
  Add Registry items under Preferences > Windows Settings > Registry, using the keys and value
  names here. This lets you use item-level targeting (by group, site, OS and so on).
  For a fixed setting write to SOFTWARE\Policies\Daleris. For a default that only the
  first deployment should set, write to SOFTWARE\Daleris\Defaults with the action "Create".
  Values can be REG_DWORD or REG_SZ, and the search lists REG_MULTI_SZ, one item per line. Preferences stay in the registry after the item is removed
  unless you tick "Remove this item when it is no longer applied".

POLICIES FROM 0.0.9 AND EARLIER
  ExplorerColours and ExplorerLines are now Look, and ExplorerMica is WindowBackground. The old names
  still count where the new one isn't set. Theme and AccentColor now apply with either look.
  WindowTransparency no longer makes the window see-through by itself: set WindowBackground to clear.

VALUES
  Name                      Type      Meaning
  ShowHiddenItems           DWORD     0 off, 1 on
  HideDotfiles              DWORD     0 off, 1 hides names that start with a dot. An item is hidden if this or ShowHiddenItems hides it.
                                      Windows only: on Linux and macOS those names are hidden items, see ShowHiddenItems
  Look                      SZ        explorer (the default on Windows) or daleris (the default elsewhere): whether Daleris
                                      looks like Windows Explorer or like itself. It decides nothing else
  WindowBackground          SZ        solid, mica (Windows 11, 22H2 and later, and the default there) or clear: what's
                                      behind everything in the window. Takes effect when Daleris starts
  ExplorerMicaBar           DWORD     1 on, 0 off: with WindowBackground mica, a little of it through the tab in front and
                                      the address bar, as in Explorer. On by default
  OpenNewDrives             DWORD     1 on, 0 off: a tab opens when Windows opens a drive that was just connected, such
                                      as a USB stick. Windows only
  StartNewWindow            DWORD     1 on, 0 off: starting Daleris again, from Start, the taskbar or Win+E, opens a new
                                      window; off, a new tab in the open one. Windows only
  ShowIntroduction          DWORD     1 on (the default), 0 off: the introduction comes up by itself the first time a person
                                      starts Daleris. Off, it's still in Settings > General
  ShareTransferNotes        DWORD     1 on, 0 off: while copying, moving or deleting on a network share, or with files open
                                      there, Daleris leaves a small hidden note in the folder (.daleris-transit-*), with the
                                      person's name and Windows account picture, so Daleris on other PCs shows it, and removes it
                                      when done. Off by default
  KeepHistory               DWORD     1 on (the default), 0 off: what's done to files is written down, on this PC only, for
                                      Settings > History
  HistoryDays               DWORD     how many days that's kept, 90 by default, 0 for good
  RememberRecent            DWORD     1 on (the default), 0 off: the last 50 addresses gone to and the last 50 searches are
                                      remembered, on this PC only, for the lists under the address bar and the search box
  DownloadsFolder           SZ        the folder downloads go to, the person's Downloads folder unless set. %USERPROFILE%
                                      and other environment variables work, and on Linux and macOS ~
  DownloadsByType           DWORD     1 on, 0 off (the default): pictures, videos, music, documents, archives and programs
                                      each go into a folder of their own in there
  DownloadsAtOnce           DWORD     1 to 10: how many downloads run at the same time, 3 by default. The others wait
  DownloadsConnections      DWORD     1 to 16: in how many pieces at once a large file comes, 6 by default
  DownloadsLimit            DWORD     the most KB a second for all downloads together, 0 (the default) for no limit
  BrowserDownloads          DWORD     1 on (the default), 0 off: the browsers' extension may hand downloads to Daleris
  DownloadWindow            SZ        the small window for downloads from the browser: start (the default), end (only when
                                      one is done) or none
  CheckDownloads            DWORD     1 on (the default), 0 off: Microsoft Defender looks at each download before it's there
  SandboxInternet           DWORD     1 on, 0 off (the default): what's opened in Windows Sandbox can reach the internet
  TorrentsShare             SZ        how long a finished torrent is given to others: off (the default), ratio (until as much
                                      was given as taken) or always. While it's fetched it's always shared
  TorrentsUploadLimit       DWORD     the most KB a second given to others by all torrents together, 0 (the default) for no
                                      limit
  TorrentsOpenPort          DWORD     1 on, 0 off (the default): asks the router for a port (UPnP) while a torrent is on
  TorrentsOpenLinks         DWORD     1 on, 0 off (the default): magnet links and .torrent files open with Daleris, for each
                                      person on their own. Windows and Linux
  ShowGit                   DWORD     1 on (the default when git is installed), 0 off: everything about Git in folders
  GitMarks                  DWORD     1 on (the default), 0 off: marks on changed, new, staged and ignored files
  GitBranch                 DWORD     1 on (the default), 0 off: the branch in the ribbon bar
  GitHideIgnored            DWORD     1 on, 0 off (the default): files a repository ignores aren't listed
  GitNetwork                DWORD     1 on, 0 off (the default): on network drives too, where git reads every file's
                                      details over the network
  GitColumnMessage          DWORD     1 on, 0 off (the default): a column in the Details view with each item's last commit
  GitColumnAuthor           DWORD     1 on, 0 off (the default): one with who made it
  GitColumnDate             DWORD     1 on, 0 off (the default): one with when it was made
  GitProjectsFolder         SZ        where repositories go that are cloned, Projects in the person's Home by default.
                                      %USERPROFILE% and other environment variables work, and on Linux and macOS ~
  GitProjectsSorted         DWORD     1 on, 0 off (the default): a clone goes into a folder for its server and its owner in
                                      the folder for projects
  GitOpenClones             DWORD     1 on (the default), 0 off: a repository that was just cloned opens in a new tab
  GitFetch                  DWORD     1 on, 0 off (the default): asks the server every ten minutes what's new, for the
                                      repository on screen
  GitChangesStay            DWORD     1 on, 0 off (the default): switching branches stashes what's changed on the one that's
                                      left, and brings back what was left on the other
  GitServers                SZ       what runs on which server, separated by |, as in
                                      git.example.org=forgejo|code.example.org=gitlab. One of github, gitlab, forgejo
                                      (also for Gitea) and other
  TransferWindow            SZ        where the window for file transfers comes up: float (the middle of the screen, the
                                      default), top_left, top_right, bottom_left, bottom_right or none. It always comes up
                                      when something needs an answer
  TransferStatusBar         DWORD     1 on (the default), 0 off: every window's bottom bar shows all file transfers and
                                      downloads
  ActivityButton            DWORD     1 on (the default), 0 off: a button beside the search box shows what's running and
                                      what happened. While it's on, the bottom bar shows no progress
  DefaultSort               SZ       name, modified, created, type, extension or size: how a folder is sorted until someone chooses
  DefaultSortAscending      DWORD     1 from A, the oldest or the smallest, 0 the other way round
  FoldersFirst              DWORD     1 keeps folders above files by default, 0 mixes them in
  DownloadsNewestFirst      DWORD     1 opens the Downloads folder newest first with folders mixed in, 0 treats it like any other
  ShowPreviewPane           DWORD     0 off, 1 on
  ShowFileExtensions        DWORD     0 off, 1 on
  DefaultView               DWORD     0 details, 1 large icons
  Theme                     DWORD     0 follow Windows, 1 dark, 2 light
  AccentColor               DWORD     7 Windows accent colour, 0 to 6 the colours in Settings, left to right
  Language                  SZ        system (the default: the language Windows is shown in, or English if Daleris
                                      hasn't got it), en, de or it
  IconPack                  SZ        system (Windows icons, Windows only), flat (Objects), sheets, phosphor, or the name
                                      of a folder in %APPDATA%\Daleris\icon packs
  AppIcon                   SZ        tempo (the default) or tabs: Daleris's own icon
  FolderIcons               DWORD     1 on, 0 off: folders with a well-known name, such as AppData or .git, have an icon of
                                      their own. Not with the Windows icons
  FolderIconsWindows        SZ        with the Windows icons, what folders with a well-known name show: off (Windows's plain
                                      folder, the default), flat (Objects), sheets or phosphor
  SystemPlaceIcons          DWORD     1 on, 0 off (the default): with another icon pack than Windows's, personal folders,
                                      This PC, drives and cloud drives keep Windows's icons
  FileIcons                 SZ        with another icon pack than Windows's, which files keep their own icon: pack (none, the
                                      default), own (those that bring one, such as programs and shortcuts) or apps (also those
                                      an installed app has one for)
  IconGaps                  SZ        with the Windows icons, what files show whose type Windows doesn't know: off (its blank
                                      page, the default), flat (Objects), sheets or phosphor
  TopicBadges               SZ        large (only with large icons, the default), always, rest (not on the selected item
                                      or the one pointed at) or never: the small badge for what a file is about, such as an invoice
  RowHeight                 DWORD     0 compact, 1 normal, 2 comfortable
  Animations                SZ        whether things move: system (as Windows or the desktop is set, the default), on or off
  WindowTransparency        DWORD     0 to 100, 50 by default: with WindowBackground clear, how much of what's behind the
                                      window shows through it, in percent
  WindowFrost               DWORD     1 on (the default), 0 off: with WindowBackground clear, what's behind is blurred. Windows 11
                                      (22H2 and later), macOS and KDE
  MenuTransparency          DWORD     0 to 100: how much of what's behind a menu shows through it, in percent
  MenusLikeWindow           DWORD     1 on (the default), 0 off: over a see-through window, menus are as transparent as it is,
                                      whatever the next one and the one above say
  MenuBlur                  DWORD     0 to 100: how blurred that is, in percent
  ZoomDetails               DWORD     60 to 300: how large the Details view is drawn, in percent
  ZoomLargeIcons            DWORD     60 to 300: how large the large icons are drawn, in percent
  WindowButtons             SZ        Linux only: the buttons in Daleris's title bar: auto (the ones the desktop gives its
                                      windows, the default), all, close or none
  CustomTitleBar            DWORD     0 standard Windows title bar, 1 Daleris title bar
  TitleBarLogo              DWORD     0 off, 1 on
  TitleBarName              DWORD     0 off, 1 on
  TitleBarSettingsButton    DWORD     0 off, 1 on
  TitleBarDownloadsButton   DWORD     0 off, 1 on
  FactoryReset              DWORD     1 on, 0 off: the button in Settings > About & updates that sets everything back. In
                                      the settings file it's factory_reset=0
  TitleBarBrandSettings     DWORD     1 on, 0 off: with TitleBarLogo or TitleBarName, they open Settings and the settings
                                      button isn't shown
  ReopenTabs                DWORD     0 off, 1 on
  NoTabs                    DWORD     0 off, 1 on: every folder opens in a window of its own
  OpenArchives              DWORD     1 on, 0 off: ZIP, 7z, RAR and tar files open like folders
  TwoPanes                  DWORD     0 off, 1 on: windows open with two folders side by side
  NewTabOpens               SZ        thispc (the default), home, same (the folder of the tab in front), or a folder's
                                      path: where a new tab opens. With Shift, it's always the folder of the tab in front
  WindowsPropertiesDialog   DWORD     0 Daleris's, 1 the Windows dialog
  FolderSizes               DWORD     0 off, 1 on
  FolderSizesNetwork        DWORD     1 on, 0 off: folder sizes on network drives too. Off by default: counting
                                      walks every folder below on the server
  SearchSubfolders          DWORD     0 off, 1 on
  SearchNetworkSubfolders   DWORD     1 on, 0 off: subfolders are searched on network drives too. Off by default:
                                      it lists every folder below on the server, which loads it and can look like
                                      ransomware to antivirus there
  SearchInsideFiles         DWORD     1 on, 0 off: words are found in the text of files as well as in names. Off by
                                      default. Files that are only in the cloud are never opened
  SearchRegex               DWORD     0 off, 1 on
  SearchHideSubfolders      DWORD     1 on, 0 off: the search box has no subfolders switch; SearchSubfolders still
                                      decides. On by default on Windows
  SearchHideInsideFiles     DWORD     1 on, 0 off: the search box has no switch for searching inside files.
                                      SearchInsideFiles, or else the person's own choice in Settings, still decides,
                                      and content:word can still be written. Off by default
  SearchHideRegex           DWORD    1 on, 0 off: the search box has no .* switch. SearchRegex, or else the person's
                                      own choice in Settings, still decides whether searches are regular expressions.
                                      On by default
  SearchHideHelp            DWORD     1 on, 0 off: the search box has no ? button, with the search syntax, Search all
                                      drives and Rescan the index. On by default
  SearchSkipAppData         DWORD     1: search never finds folders named AppData
  SearchSkipWindows         DWORD     1: search never finds folders named Windows, Program Files, Program Files (x86),
                                      ProgramData, $Recycle.Bin, System Volume Information, $WinREAgent or Recovery
  SearchSkipDeveloperFiles  DWORD     1: search never finds folders named node_modules, .git, .svn, target, __pycache__,
                                      .cache, .cargo, .rustup, .npm, .gradle, .venv or venv
  SearchSkipCloudFolders    DWORD     1: search never finds folders named OneDrive, Dropbox, Google Drive or iCloudDrive
  SearchSkipTempFiles       DWORD     1: search never finds .tmp, .temp, .log, .bak or .dmp files
  SearchSkipProgramParts    DWORD     1: search never finds .dll, .sys, .mui, .cat, .pdb, .obj or .lib files
  SearchSkipHidden          DWORD     1: search never finds hidden items, even when hidden items are shown
  SearchSkipSystem          DWORD     1: search never finds what Windows marks as system files, such as desktop.ini.
                                      On unless set to 0. Windows only
  SearchSkipFolders         MULTI_SZ  folders search never finds, with everything in them. %USERPROFILE% and other
                                      environment variables work, and on Linux and macOS ~
  SearchSkipFolderNames     MULTI_SZ  folder names search never finds, wherever they are
  SearchSkipFileTypes       MULTI_SZ  file types search never finds, written .iso, iso or *.iso
  SearchSkipPatterns        MULTI_SZ  regular expressions: search never finds a path that matches one. See SEARCH below.
                                      The four lists take one item per line. All but SearchSkipPatterns can also be
                                      REG_SZ with items separated by |; for SearchSkipPatterns a REG_SZ holds one pattern
  AutomaticUpdates          DWORD     0 off, 1 on. Off, people can still look for an update and install it from Settings
  RibbonLeft                SZ        ribbon items on the left, in order, separated by |
  RibbonRight               SZ        ribbon items on the right, in order, separated by |
  RibbonHidden              SZ        ribbon items that are switched off, separated by |
  RibbonColours             DWORD     1 on, 0 off: cut, copy, paste, rename and delete in colour, in the ribbon bar and
                                      in the right-click menu
  SidebarHiddenSections     SZ        any of quick, cloud, pc, network, searches, separated by |
                                      (as a default this only applies the first time the app runs)
  SidebarPins               SZ        folders pinned to the sidebar, separated by |. section>folder pins to a
                                      section (quick, cloud, pc, network), a plain folder to Quick access.
                                      %USERPROFILE% and other environment variables work, and on Linux and macOS ~
                                      (as a default this only applies the first time the app runs)
  SidebarOrder              SZ        sections in order, any of quick, cloud, pc, network, searches, separated by |
                                      (as a default this only applies the first time the app runs)
  ContextMenuHidden         SZ        right-click menu items never shown, separated by |. See MENU ITEMS below
  ContextMenuMoreOptions    SZ        right-click menu items moved into Show more options, separated by |
  ContextMenuOrder          SZ        right-click menu items in order, separated by |. Items left out follow.
                                      sep is a divider
  ContextMenuGroups         SZ        submenus of your own in the right-click menu, separated by |. Each is
                                      name>item>item, such as Rotate>v:rotate90>v:rotate270
  ContextMenuIcons          MULTI_SZ  icons for items and groups in the right-click menu, one per line, each
                                      item>icon. See MENU ICONS below
  CustomCommands            SZ        commands in the right-click menu, separated by |. Each is name>command or
                                      name>items>command, items being all, files, folders, background or
                                      ext:jpg,png, or ribbon for the ribbon bar. {path}, {paths}, {name} and {dir} work in the command.
                                      The command can't hold | or >. As a fixed value it replaces people's own
                                      commands, which come back without it
                                      (as a default this only applies the first time the app runs)
  KeyboardShortcuts         MULTI_SZ  keys for commands, one command per line, each command>keys. See SHORTCUTS below

  ExplorerOpenFolders       DWORD     0 off, 1 on. Folders from the desktop, Start and most apps open in Daleris
  ExplorerWinE              DWORD     0 off, 1 on. Win + E opens Daleris, through the setting Windows reads for it
  ExplorerWinEHook          DWORD     0 off, 1 on. Win + E through a keyboard hook in a small background program
  ExplorerSelectFile        DWORD     0 off, 1 on. "Show in folder" selects the file (needs ExplorerOpenFolders)
  ExplorerSingleWindow      DWORD     0 off, 1 on. New folders become tabs in the running window
  ExplorerFileDialogs       DWORD     0 off, 1 on. Open and Save dialogs use Daleris (loads a DLL into apps, see below)
  ExplorerDialogJump        DWORD     0 off, 1 on. Ctrl + G takes a Windows file dialog to the Daleris folder
  ExplorerDialogLog         DWORD     0 off, 1 on. The DLL writes what it decides to %LOCALAPPDATA%\Daleris\logs\file-dialogs.log
  ExplorerReadyWindow       DWORD     0 off, 1 on (the default). While a Win + E switch is on, a window waits out of sight
                                      from sign-in so Win + E shows one at once
  ExplorerDialogExclusions  SZ        apps that keep the Windows file dialog, separated by |, as names or folders

  Ribbon items: new sep1 cut copy paste rename delete sep2 sort filter view more terminal hidden panes preview
                downloads duplicates clone git
  Also as many dividers as needed, sep3, sep4 and so on, and commands from CustomCommands for ribbon, as bar: and the
  name in lower case.
  Fixing RibbonLeft or RibbonRight shows only the items listed on either side.

LOCKS (under the fixed keys only: DWORD, 1 turns it on)
  LockRibbon                The ribbon bar uses the policy values and built-in layout, and cannot be customized.
  LockSidebar               The sidebar cannot be rearranged, hidden or pinned to. Sections can still open and close.
  LockContextMenu           The right-click menu cannot be customized.
  DisableCustomCommands     Commands people added are not shown or run, and none can be added.
  DisableUpdates            Daleris does not look for updates or install them, not even from Settings.
  DisableTorrents           Daleris takes no magnet links and .torrent files, shows nothing about them, and connects to nobody
                            for them. A .torrent file on a website is downloaded like any other file.

UPDATES ON A PC-WIDE INSTALL
  A task, "Daleris Updater", installs them as SYSTEM, which can't see anyone's user policies or settings.
  So for those installs, set AutomaticUpdates and DisableUpdates under Computer Configuration (HKLM).
  The task goes by, in order: DisableUpdates, a fixed AutomaticUpdates, the switch in Settings (which is
  kept in %ProgramData%\Daleris\auto-update.txt for the whole PC), a default AutomaticUpdates. Otherwise it's on.
  A fixed AutomaticUpdates of 1 means no user of the PC can turn updates off.

MENU ITEMS
  ContextMenuHidden, ContextMenuMoreOptions, ContextMenuOrder and ContextMenuGroups name items like this:
    Daleris's own   app:newtab, app:newwindow, app:terminal, app:openwith, app:runadmin, app:location,
                    app:linktarget, app:copycontents, app:pin, app:new, app:newtext, app:paste, app:sort,
                    app:refresh, app:selectall, app:deleteperm, app:disconnect, app:cloudkeep, app:cloudfree,
                    app:gitopen, app:gitlink, app:properties, app:moresub (Show more options), app:more (the classic Windows menu),
                    app:customize
    Windows'        v: and the verb, such as v:open, v:edit or v:print
                    or l: and the label in lower case, such as l:scan with microsoft defender
    A divider       sep, as often as needed, in ContextMenuOrder and in a group
    A group         group: and its name in lower case, such as group:rotate
  Without sep in ContextMenuOrder, the menu has its usual dividers. With one or more it has only those. One at the top
  or bottom is never shown, nor two in a row, so an order that begins with sep and has no other has none at all.
  A divider for Show more options needs a number, sep1, sep2 and so on, and is named in ContextMenuMoreOptions too.
  A group stands where ContextMenuOrder has it, or else where its first item was, with the icon of the first item that
  has one. A menu that has none of its items doesn't show it. Its name can't hold | or >. The other lists can hide a
  group or move it into Show more options, and hide items in it.
  Items people move under Settings > Right-click menu are written to the settings file as menu= lines, which show
  the name to use for any item. A fixed hidden or more-options list sets the whole menu: items it doesn't name go
  where Daleris puts them, and the menu can't be customized. Any of the first three as a default applies to each item
  until the person moves it, and default groups until the person changes one. Fixed groups replace people's own.

MENU ICONS
  ContextMenuIcons gives an item of the menu, a command from CustomCommands or a group from ContextMenuGroups its
  icon. Each line is item>icon. The item is custom: and the command's name, bar: and the name of one on the ribbon
  bar, or group: and the group's, in lower case. The icon is the name of one of Daleris's, or the whole text of an SVG on the same line. An example, with the command and the group:
    CustomCommands     Resize>ext:jpg,png>magick {path} -resize 50% small.png
    ContextMenuGroups  Pictures>custom:resize>v:rotate90>v:rotate270
    ContextMenuIcons   group:pictures>background
                       custom:resize><svg viewBox="0 0 16 16"><path fill="none" stroke="#00f" d="M2.5 2.5h11v11h-11z"/></svg>
  Daleris's icons: star pin link library shelf stash folder explorer picture palette search info same keyboard menu sidebar newfolder newfile openfile openwith zip cut copy copypath paste
                   rename delete add edit save print background rotateright rotateleft undo refresh history send
                   share people cast download web terminal branch settings properties shield elevated eye sort
                   filter list grid pane panes dotfile ending back forward up down hide cloud eject
                   netdrive stop close check more
  In an SVG black stands for the colour of the text, #00f for the accent colour and #0f0 for what lies on that. One
  with any other colour is shown in its own colours. An SVG can have 16 KB. It can't have text, pictures, filters or
  dashed lines, nor anything from another file; one that can't be drawn is ignored, and the log says so.
  The easiest way to one: choose it in Settings > Right-click menu, and copy it from its micon= line in the settings
  file, where it's cleaned and on one line. Keep them small, as every PC gets them with the rest of the policy.
  A fixed icon holds for the item it names, and people can still choose the others. A default one holds until the
  person chooses another.

SHORTCUTS
  KeyboardShortcuts gives commands other keys than their usual ones. Each line is command>keys, with a comma between
  two keys, and nothing after the > for none at all:
    KeyboardShortcuts  refresh>F5,Ctrl+Shift+R
                       deleteperm>
  Commands: open openapart quicklook properties menu classicmenu copy cut paste copypath rename delete deleteperm undo
            newfolder selectall shelfput back forward up refresh address search savesearch pane shelf downloads
            activity settings icons details preview dotfiles fitcolumns larger smaller usualsize newtab sametab reopentab
            closetab nexttab previoustab tab1 to tab8 lasttab newwindow maximize
  Keys: Ctrl, Shift and Alt, each with a + after it, then a letter, a digit, F1 to F24, Enter, Space, Backspace, Delete,
        Insert, Tab, Left, Right, Up, Down, Home, End, PageUp, PageDown, Menu, Plus, Minus, Comma or Period. A letter, a
        digit, Tab and the keys that move through a list need Ctrl or Alt.
  A key belongs to one command: a fixed one is taken from any other command that has it, a default one gives way to
  the person's. Lines that make no sense are ignored. A fixed line holds for the command it names, and people can still
  change the others. The settings file has the same lines after shortcut=, for the commands a person changed.

SEARCH
  What search never finds isn't a result, and search doesn't look inside a folder it leaves out. A search
  started in such a folder, or in one below it, does look there. Browsing still
  shows everything. People tick the same groups and fill the same lists under Settings > Search >
  Leave out of search.
  A fixed list is added to people's own rules: they can't remove its items, but they can still add their own.
  A default list is the list people start with. The group switches work like any other value and cover the whole
  group: people can tick a group's items one by one, but a fixed group is all on or all off. To leave out only
  part of a group for everyone, put those names in SearchSkipFolderNames or SearchSkipFileTypes instead.
  Patterns are matched against the full path, whatever the case. A folder's path ends in \ when it's matched, so
  \\Payroll\\ leaves out every Payroll folder with everything in it, and \.(key|pem|pfx)$ leaves out keys and
  certificates. A pattern that isn't valid is ignored, and Settings shows why.
  System files are left out unless SearchSkipSystem is 0.

WINDOWS EXPLORER INTEGRATION
  The Explorer values above only mean something on Windows, and are ignored on Linux and macOS.
  Everything they change is in each person's own HKCU, so they work per user, never per machine, whichever part of
  Group Policy sets them.
  Fixed to 0: what the switch wrote is removed when Daleris next runs for that person, or within 30 seconds if it's
  running. Until then the launcher and the DLL read the same policy and step aside by themselves: a folder opens in File
  Explorer and an app gets the Windows dialog, straight away.
  Fixed to 1, or as a default: it can only be registered from that person's own session, so it takes effect once Daleris
  has run for them. Nothing is set up for someone who has never started Daleris.
  ExplorerFileDialogs loads an unsigned DLL into apps, when they open a dialog. Games, launchers, anti-cheat and security
  software are always left alone, as are elevated, sandboxed and Microsoft Store apps. Check it with your antivirus or
  application control policy before deploying it. It's not offered on ARM PCs.
  daleris --restore-explorer removes everything Daleris wrote for the person who runs it, and nothing else.

Each person's own choice is kept underneath a fixed setting and comes back if the policy is removed.

LINUX AND MACOS
  Linux:  /etc/daleris/policy.conf
  macOS:  /Library/Application Support/Daleris/policy.conf

  It must belong to root and be writable by no one else (chown root, chmod 644); Daleris ignores the
  file otherwise, and says so in its log. It uses the names above, one per line, as text. Values before any
  heading, or after [Fixed], are fixed. Those after [Recommended] are defaults:

    # a comment
    AutomaticUpdates=0
    DisableCustomCommands=1
    [Recommended]
    Theme=2
    IconPack=phosphor

  The search lists take a line per item, repeating the name:

    SearchSkipPatterns=/Payroll/
    SearchSkipPatterns=\.(key|pem|pfx)$
