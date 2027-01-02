// What the background and the popup share.

/** What Daleris is registered as with the browser, see src/browser.rs. */
const HOST = "io.github.mydrift_user.daleris";

const settings = () => chrome.storage.local.get({
  on: true,
  // in megabytes; smaller files stay with the browser
  smallest: 0,
  // the sites whose downloads stay with the browser
  leave: [],
});

/** Starts Daleris for one message and gives back its answer. Fails when it isn't there. */
const tell = (message) => chrome.runtime.sendNativeMessage(HOST, message);

/** Asks Daleris for the Git servers it knows, and gives those the entry in the page and in the right-click menu. */
async function learnGit() {
  const a = await tell({ git: "hosts" }).catch(() => null);
  const git = { on: a?.ok === true, hosts: {} };
  for (const server of String((git.on && a.hosts) || "").split(" ")) {
    // strict, as one that makes no pattern would keep all the others from having theirs
    const [, host, kind] = /^([a-z\d-]+(?:\.[a-z\d-]+)*(?::\d+)?)=(github|gitlab|forgejo)$/i.exec(server) || [];
    if (host) git.hosts[host.toLowerCase()] = kind;
  }
  await chrome.storage.local.set({ git });
  const { hosts } = await gitState();
  // a pattern without a port is for all of them
  const matches = [...new Set(Object.keys(hosts).map((h) => `https://${h.replace(/:\d+$/, "")}/*`))];
  // all of it each time: Chromium forgets what an update leaves out
  const script = { id: "git", matches, js: ["git.js", "page.js"], runAt: "document_idle", persistAcrossSessions: true };
  const [there] = await chrome.scripting.getRegisteredContentScripts({ ids: ["git"] });
  await (there ? chrome.scripting.updateContentScripts([script]) : chrome.scripting.registerContentScripts([script]));
  for (const id of GIT_MENU) await chrome.contextMenus.update(id, { documentUrlPatterns: matches });
  return { on: git.on, hosts };
}

/** Runs something in a page, null where that isn't possible. */
const inPage = (tab, what) => chrome.scripting.executeScript({ target: { tabId: tab.id }, ...what }).then(([r]) => r?.result, () => null);

/** Remembers the server of a page that looks like one of a Git server. Its kind, null if it isn't one. */
async function recognise(tab) {
  const kind = await inPage(tab, { func: looksLike });
  const { host } = new URL(tab.url);
  if (!Object.hasOwn(GIT_NO_OWNER, kind || "") || !/^[a-z\d-]+(\.[a-z\d-]+)*(:\d+)?$/.test(host)) return null;
  const { seen } = await chrome.storage.local.get({ seen: {} });
  delete seen[host];
  // a hundred are plenty, and this one is among them
  await chrome.storage.local.set({ seen: Object.fromEntries([...Object.entries(seen), [host, kind]].slice(-100)) });
  await learnGit();
  return kind;
}

/** Tells Daleris what was chosen for a repository. Before that also which kind of server it's on, if Daleris doesn't
 *  know: the links to its pages depend on it. */
async function tellGit(item, repo) {
  const { git } = await chrome.storage.local.get({ git: { hosts: {} } });
  const { host } = new URL(repo.url);
  if (!Object.hasOwn(git.hosts, host)) await tell({ git: "server", url: `https://${host}/`, kind: repo.kind }).catch(() => {});
  return tell(gitMessage(item, repo));
}

/** The entries for the right-click menu, called as their texts. One of them is seen at a time. */
const GIT_MENU = ["gitClone", "gitOpen", "gitCopy"];

/** What Daleris is told for each of them. */
const gitMessage = (item, { url, file }) =>
  item === "gitClone" ? { git: "clone", url: url + ".git" } : item === "gitCopy" ? { git: "open", url, ...file } : { git: "open", url };

const isWeb = (url) => /^https?:\/\//i.test(url || "");

const siteOf = (url) => (isWeb(url) ? new URL(url).hostname.replace(/^www\./, "") : "");

/** Is this address on one of the sites, or on a part of it such as files.example.org? */
const isOn = (sites, url) => {
  const host = siteOf(url);
  return sites.some((s) => s && (host === s || host.endsWith("." + s)));
};
