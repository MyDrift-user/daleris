# Daleris in the browser

Downloads you start in Chrome, Edge, Brave, Chromium, Vivaldi or Firefox go to Daleris, together with your sign-in on the site, so files behind a login work too. If Daleris isn't there, doesn't answer or doesn't take a download, the browser does it as usual.

- A right-click on a link, a picture, a video or a sound has **Download with Daleris**.
- The button in the toolbar turns it off, everywhere or on one site, and sets the smallest size: anything smaller stays with the browser.
- What a page makes by itself, what comes back from a form, and what another extension downloads always stay with the browser.

## Installing it now

It isn't in the stores yet; that comes later. Until then:

1. Tell your browsers about Daleris, once: `daleris --browsers on`. That's for your account only, and for every browser you have by then. `daleris --browsers off` takes it back, and so does uninstalling on Windows.
2. Get the extension ready with `extension/package.sh`, which needs `zip`. It puts a folder for each kind of browser in `target/extension`. (For Chrome and the others you can also use this folder as it is.)
3. **Chrome, Edge, Brave, Chromium, Vivaldi:** open `chrome://extensions`, turn on **Developer mode**, choose **Load unpacked** and pick `target/extension/chromium`.
   **Firefox:** open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and pick `target/extension/firefox/manifest.json`. Firefox forgets it when it closes, as it only keeps add-ons signed by Mozilla.

For private windows, allow the extension there in the browser's own page for it. Browsers installed as Flatpak or Snap may not be able to start Daleris, as they run closed off from other programs.

## What it may do, and why

| Permission | Why |
|---|---|
| `downloads` | To see a download start, and to stop the browser's own once Daleris has it |
| `nativeMessaging` | To hand it to Daleris on the same computer |
| `cookies` | To give Daleris your sign-in for the file's address, and only for that one |
| `http://*/*`, `https://*/*` | Browsers only give the cookies of sites an extension may see, and a download can come from any site. No page is read or changed |
| `webRequest` | To know which downloads came from sending a form: Daleris couldn't ask for those again. Nothing is stopped or changed, and nothing kept but the addresses of the last forms, in memory |
| `contextMenus` | For **Download with Daleris** in the right-click menu |
| `storage` | For the three choices in the toolbar button |

Nothing goes to anyone but Daleris: address, page it was on, file name, cookies, the browser's name for itself and whether the window is private.

## For developers

There is no build step. `manifest.json` is for Chromium browsers, `manifest.firefox.json` for Firefox; `cargo test browser` checks that they agree, and that `src/browser.rs`, which answers them, knows their ids. The `key` in the first gives the extension the same id everywhere. A store may give it another, which then has to be added to `CHROMIUM_IDS`.
