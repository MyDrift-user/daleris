# Daleris in the browser

Downloads you start in Chrome, Edge, Brave, Chromium, Vivaldi or Firefox go to Daleris, together with your sign-in on the site, so files behind a login work too. If Daleris isn't there, doesn't answer or doesn't take a download, the browser does it as usual.

- A right-click on a link, a picture, a video or a sound has **Download with Daleris**.
- The button in the toolbar turns it off, everywhere or on one site, and sets the smallest size: anything smaller stays with the browser.
- What a page makes by itself, what comes back from a form, and what another extension downloads always stay with the browser.

On GitHub, GitLab, Forgejo and Gitea, the menu with the clone address and "Download ZIP" also has **Clone with Daleris**. One click clones the repository, and when there's a copy on this computer already it's **Open in Daleris** instead. The toolbar button and the right-click menu of a repository's page have it too, and on the page of a file or folder **Open my copy** leads to the same one here. It needs Git switched on in Daleris, in Settings > Git.

github.com, gitlab.com and codeberg.org are known, and so are the servers in Settings > Git. On any other server open the toolbar button and choose **This is a Git server**. That's for servers with https, and at the top of their address: not for one at `example.org/git/`.

## Installing it now

It isn't in the stores yet; that comes later. Until then:

1. In Daleris, switch on **Settings > Downloads > Take over downloads from the browser**, or run `daleris --browsers on`. That's for your account only, and for every browser you have by then. The switch or `daleris --browsers off` takes it back, and so does uninstalling on Windows.
2. Download it from the [latest release](https://github.com/MyDrift-user/daleris/releases/latest): `...-browser-extension-chromium.zip` for Chrome, Edge, Brave, Chromium and Vivaldi, `...-browser-extension-firefox.zip` for Firefox.
3. **Chrome, Edge, Brave, Chromium, Vivaldi:** open `chrome://extensions`, turn on **Developer mode**, extract the ZIP to a folder that stays, choose **Load unpacked** and pick that folder.
   **Firefox:** open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and pick the ZIP. Firefox forgets it when it closes, as it only keeps add-ons signed by Mozilla.

For private windows, allow the extension there in the browser's own page for it. Browsers installed as Flatpak or Snap may not be able to start Daleris, as they run closed off from other programs.

## What it may do, and why

| Permission | Why |
|---|---|
| `downloads` | To see a download start, and to stop the browser's own once Daleris has it |
| `nativeMessaging` | To hand it to Daleris on the same computer |
| `cookies` | To give Daleris your sign-in for the file's address, and only for that one |
| `http://*/*`, `https://*/*` | Browsers only give the cookies of sites an extension may see, and a download can come from any site. Pages are left alone but for two cases: those of Git servers you know, see `scripting`, and the one that's open when you open the toolbar button, which is looked at once to see whether it's from a Git server |
| `webRequest` | To know which downloads came from sending a form: Daleris couldn't ask for those again. Nothing is stopped or changed, and nothing kept but the addresses of the last forms, in memory |
| `scripting` | To put **Clone with Daleris** in the menu on the pages of Git servers: github.com, gitlab.com, codeberg.org and those Daleris knows. Nothing runs on any other site |
| `contextMenus` | For **Download with Daleris** and **Clone with Daleris** in the right-click menu |
| `storage` | For the three choices in the toolbar button, and the Git servers Daleris knows |

Nothing goes to anyone but Daleris. For a download that's the address, the page it was on, the file name, cookies, the browser's name for itself and whether the window is private. For a repository it's the address, and the file's or folder's when you open that. Daleris is asked whether it has a copy when you look at a repository's page, but in a private window only once you click there or open the toolbar button.

What to clone comes from the page's address, never from what's written in the page, and only a real click counts. A Git server's own scripts can see that the entry is there, so that you have Daleris, but not what it says, so not whether you have a copy.

## For developers

There is no build step. `extension/package.sh` makes a folder for each kind of browser in `target/extension`, to load as it is. `manifest.json` is for Chromium browsers, `manifest.firefox.json` for Firefox; `cargo test browser` checks that they agree, and that `src/browser.rs`, which answers them, knows their ids. `node extension/test.mjs` checks which addresses are taken for a repository. The `key` in the first gives the extension the same id everywhere. A store may give it another, which then has to be added to `CHROMIUM_IDS`.
