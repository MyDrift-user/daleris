# Daleris in the browser

Downloads you start in Chrome, Edge, Brave, Chromium, Vivaldi or Firefox go to Daleris, together with your sign-in on the site, so files behind a login work too. If Daleris isn't there, doesn't answer or doesn't take a download, the browser does it as usual.

- A right-click on a link, a picture, a video or a sound has **Download with Daleris**.
- The button in the toolbar turns it off, everywhere or on one site, and sets the smallest size: anything smaller stays with the browser.
- What a page makes by itself, what comes back from a form, what's on a site you sign in to in the browser's own window, and what another extension downloads always stay with the browser.

On GitHub, GitLab, Forgejo and Gitea, the menu with the clone address and "Download ZIP" also has **Clone with Daleris**. One click clones the repository, and when there's a copy on this computer already it's **Open in Daleris** instead. The toolbar button and the right-click menu of a repository's page have it too, and on the page of a file or folder **Open my copy** leads to the same one here. It needs Git switched on in Daleris, in Settings > Git.

github.com, gitlab.com and codeberg.org are known, and so are the servers in Settings > Git. Any other is recognised by its pages: when an address looks like a repository's, such as `git.example.org/owner/name`, the page is asked once whether it's from GitLab, Forgejo, Gitea or GitHub. That's for servers with https, and at the top of their address: not for one at `example.org/git/`.

## Installing it

**Chrome, Edge, Brave, Chromium, Vivaldi:** add it from the [Chrome Web Store](https://chromewebstore.google.com/detail/dngbiojehmgjloocdnkgkanajmhcjhgp).

Daleris lets it in by itself once it has been started, for your account only. **Settings > Downloads > Take over downloads from the browser** or `daleris --browsers off` takes that back, and so does uninstalling on Windows. In Daleris Nightly it's off until you switch it on, as the browsers know only one Daleris.

For private windows, allow the extension there in the browser's own page for it. Browsers installed as Flatpak or Snap may not be able to start Daleris, as they run closed off from other programs.

### Firefox

It isn't in Firefox's store yet. Until then, download `...-browser-extension-firefox.zip` from the [latest release](https://github.com/MyDrift-user/daleris/releases/latest), open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and pick the ZIP. Firefox forgets it when it closes, as it only keeps add-ons signed by Mozilla.

## What it may do, and why

| Permission | Why |
|---|---|
| `downloads` | To see a download start, and to stop the browser's own once Daleris has it |
| `nativeMessaging` | To hand it to Daleris on the same computer |
| `cookies` | To give Daleris your sign-in for the file's address, and only for that one |
| `http://*/*`, `https://*/*` | Browsers only give the cookies of sites an extension may see, and a download can come from any site. Pages are left alone but for two cases: those of Git servers, see `scripting`, and those whose address looks like a repository's or that are open when you open the toolbar button, which are looked at once to see whether they're from a Git server |
| `webRequest` | To know which downloads came from sending a form: Daleris couldn't ask for those again. And which sites sign you in with the browser's own window or your PC's account, as only the browser can do that: their downloads stay with it. Nothing is stopped or changed, and nothing kept but the addresses of the last forms and the names of those sites, in memory |
| `scripting` | To put **Clone with Daleris** in the menu on the pages of Git servers: github.com, gitlab.com, codeberg.org, those Daleris knows and those that were recognised. To recognise one, three marks are looked for in a page whose address looks like a repository's, and nothing is kept unless it's a Git server's. Only with Git switched on in Daleris, and not in private windows unless you open the toolbar button |
| `contextMenus` | For **Download with Daleris** and **Clone with Daleris** in the right-click menu |
| `storage` | For the three choices in the toolbar button, and the Git servers Daleris knows or that were recognised |

Nothing goes to anyone but Daleris. For a download that's the address, the page it was on, the file name, cookies, the browser's name for itself and whether the window is private. For a repository it's the address, and the file's or folder's when you open that. Daleris is asked whether it has a copy when you look at a repository's page, but in a private window only once you click there or open the toolbar button.

What to clone comes from the page's address, never from what's written in the page, and only a real click counts. A Git server's own scripts can see that the entry is there, so that you have Daleris, but not what it says, so not whether you have a copy.

## For developers

There is no build step. `extension/package.sh` makes a folder for each kind of browser in `target/extension`, to load as it is. `manifest.json` is for Chromium browsers, `manifest.firefox.json` for Firefox; `cargo test browser` checks that they agree, and that `src/browser.rs`, which answers them, knows their ids. `node extension/test.mjs` checks which addresses are taken for a repository, and which downloads stay with the browser. The `key` in the first gives the extension the same id everywhere. The Chrome Web Store gives it another. Both are in `CHROMIUM_IDS`.
