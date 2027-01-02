// Offers each download to Daleris. The browser's own is only stopped after Daleris said it has it: whatever goes wrong
// before that, the browser goes on as if this extension weren't there.

// Chromium runs this file alone, Firefox after the other two
if (typeof importScripts === "function") importScripts("common.js", "git.js");

const FIREFOX = chrome.runtime.getURL("").startsWith("moz-");
const withoutHash = (url) => url.split("#")[0];

// ---------------------------------------------------------------- what a form sent for

// Asked for again without the form's content, the answer would be another one. A download doesn't say how it was asked
// for, so the pages' own requests are watched for it.
const posted = new Set();
const watch = (r) => {
  const url = withoutHash(r.url);
  posted.delete(url);
  if (r.method !== "GET") posted.add(url);
  if (posted.size > 50) posted.delete(posted.values().next().value);
};
// When it's sent, as Firefox can tell of the download before it tells of the answer. And when the answer comes, as
// Chromium ends this script after half a minute without anything to do, and a server can take longer than that.
const PAGES = { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "sub_frame"] };
chrome.webRequest.onBeforeRequest.addListener(watch, PAGES);
chrome.webRequest.onHeadersReceived.addListener(watch, PAGES);

// ---------------------------------------------------------------- what only the browser can sign in to

// Company sites and routers can ask for a name and password in a window of the browser's own, or for the account of the
// PC. The browser gives those by itself from then on and nobody else has them, so what's there stays with it. Kept until
// the browser closes, as it asks only once and Chromium ends this script in between.
const loginAt = (url) => "login:" + new URL(url).host;
const signsIn = async (url) => !!(await chrome.storage.session.get(loginAt(url)))[loginAt(url)];
chrome.webRequest.onHeadersReceived.addListener((r) => {
  const asks = (h) => h.name.toLowerCase() === "www-authenticate" && /^\s*(basic|digest|ntlm|negotiate)\b/i.test(h.value || "");
  if (r.statusCode === 401 && r.responseHeaders?.some(asks)) chrome.storage.session.set({ [loginAt(r.url)]: true });
}, { urls: PAGES.urls }, ["responseHeaders"]);

// ---------------------------------------------------------------- handing over

/** What Daleris needs to fetch the address as this browser would. `pages` is where it was asked for. */
async function messageFor({ url, referrer, name, hidden, storeId, pages }) {
  const { protocol, hostname } = new URL(url);
  // without this the cookies would just be missing, and a sign-in page be downloaded in the file's place
  if (!(await chrome.permissions.contains({ origins: [`${protocol}//${hostname}/*`] }))) return null;
  const ask = { url, partitionKey: {} };
  const store = storeId || (hidden && (FIREFOX ? "firefox-private" : "1"));
  if (store) ask.storeId = store;
  if (FIREFOX) ask.firstPartyDomain = null;
  // some cookies are only for this address inside one other site: those of the sites it was asked for from
  const cookies = (await chrome.cookies.getAll(ask)).filter((c) => {
    const inside = siteOf(c.partitionKey?.topLevelSite);
    return !inside || [url, referrer, ...pages].some((p) => isOn([inside], p));
  });
  return {
    url: withoutHash(url),
    referrer: referrer || "",
    cookies: cookies.map((c) => (c.name ? `${c.name}=${c.value}` : c.value)).join("; "),
    agent: navigator.userAgent,
    name: name || "",
    private: !!hidden,
  };
}

/** The download's id once Daleris has it, null if it doesn't take it or says nothing for too long. */
async function offer(message) {
  const answer = tell(message).catch(() => null);
  const first = await Promise.race([answer, new Promise((r) => setTimeout(r, 10_000, "late"))]);
  if (first === "late") {
    // the browser goes on now, so not both
    answer.then((a) => a?.ok && drop(message, a.id));
    return null;
  }
  return first?.ok ? first.id : null;
}

const drop = (message, id) => tell({ url: message.url, private: message.private, drop: id }).catch(() => {});

// ---------------------------------------------------------------- downloads the browser starts

/** The message for a download that's Daleris's to do, null for one that stays here. */
async function wanted(item) {
  const url = item.finalUrl || item.url;
  const { on, smallest, leave } = await settings();
  if (!on || !isWeb(url) || item.byExtensionId || posted.has(withoutHash(url)) || (await signsIn(url))) return null;
  const size = item.totalBytes > 0 ? item.totalBytes : item.fileSize;
  if (size >= 0 && size < smallest * 1024 * 1024) return null;
  const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  const page = tab && tab.incognito === item.incognito ? tab.url : "";
  if ([url, item.url, item.referrer, page].some((u) => isOn(leave, u))) return null;
  return messageFor({
    url,
    referrer: item.referrer,
    // Firefox gives the whole path
    name: item.filename.split(/[\\/]/).pop(),
    hidden: item.incognito,
    storeId: item.cookieStoreId,
    pages: [page],
  });
}

/** True if Daleris does it from here on. */
async function handOver(item) {
  const message = await wanted(item);
  const id = message && (await offer(message));
  if (!id) return false;
  // refused for one that has ended
  await chrome.downloads.cancel(item.id).catch(() => {});
  const [now] = await chrome.downloads.search({ id: item.id });
  if (now?.state === "complete") {
    // the browser was faster: its file is there, so that's the one
    drop(message, id);
  } else {
    await chrome.downloads.erase({ id: item.id });
  }
  return true;
}

if (chrome.downloads.onDeterminingFilename) {
  // waits with the file's name, and with asking for it, until it's told
  chrome.downloads.onDeterminingFilename.addListener((item, goOn) => {
    handOver(item).catch(() => false).then((taken) => taken || goOn());
    return true;
  });
} else {
  chrome.downloads.onCreated.addListener((item) => {
    handOver(item).catch(() => {});
  });
}

// ---------------------------------------------------------------- the right-click menu

chrome.runtime.onInstalled.addListener(async () => {
  await chrome.contextMenus.removeAll();
  chrome.contextMenus.create({
    id: "download",
    title: chrome.i18n.getMessage("menu"),
    contexts: ["link", "image", "video", "audio"],
    targetUrlPatterns: ["http://*/*", "https://*/*"],
  });
  for (const id of GIT_MENU) chrome.contextMenus.create({ id, title: chrome.i18n.getMessage(id), contexts: ["page"], visible: false });
  learnGit();
});

/** As browsers do it: another site is only told which site it was, and nothing over a connection that isn't secure. */
function referrerFor(page, url) {
  if (!isWeb(page)) return "";
  const [from, to] = [new URL(page), new URL(url)];
  if (from.protocol === "https:" && to.protocol === "http:") return "";
  return from.origin === to.origin ? from.origin + from.pathname + from.search : from.origin + "/";
}

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (GIT_MENU.includes(info.menuItemId)) {
    const repo = repoOf(tab?.url, (await gitState()).hosts);
    if (repo) await tellGit(info.menuItemId, repo).catch(() => {});
    return;
  }
  // a picture that's also a link: the picture is what was clicked
  const url = [info.srcUrl, info.linkUrl].find(isWeb);
  if (!url) return;
  const hidden = tab?.incognito;
  try {
    const referrer = referrerFor(info.frameUrl || info.pageUrl, url);
    const message = !(await signsIn(url)) && (await messageFor({ url, referrer, hidden, storeId: tab?.cookieStoreId, pages: [tab?.url] }));
    if (message && (await offer(message))) return;
  } catch {
    // the browser does it then
  }
  if (FIREFOX) chrome.downloads.download({ url, incognito: !!hidden, cookieStoreId: tab?.cookieStoreId });
  // Chromium would put it in the list of the windows that aren't private
  else if (hidden) chrome.tabs.create({ url, windowId: tab.windowId });
  else chrome.downloads.download({ url });
});

// ---------------------------------------------------------------- Git servers

chrome.runtime.onStartup.addListener(learnGit);

// A page whose address could be a repository's is looked at once it's there, unless its server is known. Nothing is kept
// of those that aren't a Git server's, and nothing is looked at in a private window or without Git in Daleris.
chrome.tabs.onUpdated.addListener(async (id, change, tab) => {
  if (change.status !== "complete" || tab.incognito) return;
  const { on, hosts } = await gitState();
  if (on && maybeRepo(tab.url, hosts) && (await recognise(tab))) await inPage(tab, { files: ["git.js", "page.js"] });
});

// Each question starts Daleris, and some sites load anew for every click. Forgotten when this script ends.
const found = new Map();
async function find(url, fresh) {
  const [answer, when] = found.get(url) || [];
  if (!fresh && Date.now() - when < 30_000) return { ...answer, when };
  const now = await tell({ git: "find", url }).catch(() => null);
  if (found.size > 100) found.clear();
  found.set(url, [now, Date.now()]);
  // switched on or off since
  const on = !!now && now.reason !== "off";
  if (on !== (await gitState()).on) learnGit().catch(() => {});
  return { ...now, when: Date.now() };
}

/** What page.js asks for. It runs beside the page's own scripts, so what it says is checked against the tab's address. */
async function fromPage(message, tab) {
  const { on, hosts } = await gitState();
  const repo = repoOf(tab.url, hosts);
  if (message.git === "menu") {
    const item = repo ? message.item : "";
    for (const id of GIT_MENU) await chrome.contextMenus.update(id, { visible: id === item });
    return null;
  }
  if (!repo || message.url !== repo.url) return null;
  if (message.git === "find") {
    // nobody is told what's looked at in a private window
    if (tab.incognito) return { ok: on, when: Date.now() };
    const answer = await find(repo.url, message.fresh === true);
    return { ok: answer.ok === true, have: answer.have === true, when: answer.when };
  }
  const item = { clone: "gitClone", open: "gitOpen" }[message.git];
  if (!item) return null;
  const answer = await tellGit(item, repo);
  return { ok: answer?.ok === true };
}

chrome.runtime.onMessage.addListener((message, sender, reply) => {
  if (sender.id !== chrome.runtime.id || !sender.tab || sender.frameId !== 0) return;
  fromPage(message, sender.tab).then(reply, () => reply(null));
  return true;
});
