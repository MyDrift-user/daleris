# Privacy: the browser extension

The extension "Daleris | Download Manager" hands what you download or clone in the browser over to Daleris, the file explorer, on the same computer. That's all it does with what it sees.

**Nothing is sent to us or to anyone else.** There's no server behind it, no statistics, no advertising and no account. We don't get, sell or share any data.

What goes from the browser to Daleris, on your computer:

- **For a download:** the file's address and name, the page it was on, the cookies for that address, so files behind a login work, the browser's name for itself, and whether the window is private. Only when you start a download that Daleris is to do.
- **For a repository:** its address, and that of the file or folder you open. When you look at a repository's page, Daleris is asked whether you have a copy. In a private window only once you click there or open the extension's button.

**To recognise Git servers**, a page whose address looks like a repository's is looked at for the marks of GitLab, Forgejo, Gitea or GitHub. What else is in it isn't read, nothing is kept or sent when it isn't a Git server's, and it's only done with Git switched on in Daleris and not in private windows.

What the extension keeps, in the browser itself: your choices in its button (on or off, sites it stays off on, the smallest size), the Git servers Daleris knows, and the names of up to a hundred Git servers it recognised. The addresses of the last forms you sent are held in memory for a moment, without what was in them, as those downloads have to stay with the browser. So are the names of sites you sign in to in the browser's own window, until the browser closes.

Daleris sends the cookies only to the site they're from, to fetch that file. It keeps them with the download, in a file in your own profile, until you take the download off its list.

Removing the extension removes what it kept. [What each permission is for](../extension/README.md#what-it-may-do-and-why)

Questions? [Open an issue](https://github.com/MyDrift-user/daleris/issues).
