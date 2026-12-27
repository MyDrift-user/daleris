const byId = (id) => document.getElementById(id);
const EVERYWHERE = { origins: ["http://*/*", "https://*/*"] };

document.documentElement.lang = chrome.i18n.getUILanguage();
for (const e of document.querySelectorAll("[data-text]")) e.textContent = chrome.i18n.getMessage(e.dataset.text);

(async () => {
  const [now, [tab]] = await Promise.all([settings(), chrome.tabs.query({ active: true, currentWindow: true })]);
  const site = siteOf(tab?.url);

  byId("on").checked = now.on;
  byId("on").onchange = (e) => chrome.storage.local.set({ on: e.target.checked });

  byId("site").title = site;
  byId("notHere").disabled = !site;
  byId("notHere").checked = isOn(now.leave, tab?.url);
  byId("notHere").onchange = async (e) => {
    // off also takes out example.org when this is files.example.org, or it would still be on
    const others = (await settings()).leave.filter((s) => !isOn([s], tab.url));
    chrome.storage.local.set({ leave: e.target.checked ? [...others, site] : others });
  };

  byId("smallest").value = now.smallest.toLocaleString(undefined, { useGrouping: false });
  byId("smallest").oninput = (e) => {
    const size = Number(e.target.value.replace(",", ".") || 0);
    e.target.setAttribute("aria-invalid", !(size >= 0));
    if (size >= 0) chrome.storage.local.set({ smallest: size });
  };

  // only shown when something is missing
  byId("away").title = chrome.i18n.getMessage("awayTip");
  tell({ hello: true }).then((a) => (byId("away").hidden = a?.ok === true), () => (byId("away").hidden = false));
  byId("access").hidden = await chrome.permissions.contains(EVERYWHERE);
  byId("access").onclick = () => {
    chrome.permissions.request(EVERYWHERE);
    window.close();
  };

  if (tab) showGit(tab);
})();

// ---------------------------------------------------------------- the repository or the Git server in the page

/** Runs something in the page that's open, null where that isn't possible. */
const inPage = (tab, what) => chrome.scripting.executeScript({ target: { tabId: tab.id }, ...what }).then(([r]) => r?.result, () => null);

/** Which Git server a page looks like it's from. Runs in the page. */
const looksLike = () => {
  const has = (what) => !!document.querySelector(what);
  if (has(`body[data-page][class*="gl-"], meta[property="og:site_name"][content="GitLab"]`)) return "gitlab";
  // Gitea is one too: Forgejo comes from it
  return has("html[data-theme] #navbar-logo") ? "forgejo" : null;
};

async function showGit(tab) {
  for (const id of [...GIT_MENU, "gitServer"]) byId(id).hidden = true;
  const { on, hosts } = await learnGit();
  if (!on || !tab.url?.startsWith("https:")) return;
  const { host, origin } = new URL(tab.url);

  if (!Object.hasOwn(hosts, host)) {
    // only here, once somebody opens this, is a page looked at that isn't a known server's
    const kind = await inPage(tab, { func: looksLike });
    if (!kind) return;
    byId("gitServer").title = chrome.i18n.getMessage("gitServerTip");
    byId("gitServer").hidden = false;
    byId("gitServer").onclick = async () => {
      if (await done("gitServer", { git: "server", url: origin + "/", kind })) showGit(tab);
    };
    return;
  }

  // a page from before the server was known
  if (!(await inPage(tab, { func: () => globalThis.dalerisGit === true }))) await inPage(tab, { files: ["git.js", "page.js"] });
  const repo = (await inPage(tab, { func: isGroupPage })) ? null : repoOf(tab.url, hosts);
  if (!repo) return;
  const answer = await tell({ git: "find", url: repo.url }).catch(() => null);
  if (!answer?.ok) return;
  for (const id of answer.have ? ["gitOpen", ...(repo.file ? ["gitCopy"] : [])] : ["gitClone"]) {
    byId(id).hidden = false;
    byId(id).title = id === "gitCopy" ? repo.file.path : repo.url;
    byId(id).onclick = async () => {
      if (!(await done(id, gitMessage(id, repo)))) return;
      if (id === "gitClone") byId(id).textContent = chrome.i18n.getMessage("gitCloning");
      setTimeout(() => window.close(), id === "gitClone" ? 1500 : 0);
    };
  }
}

/** Tells Daleris, and the button says so when it doesn't do it. */
async function done(id, message) {
  byId(id).disabled = true;
  const ok = (await tell(message).catch(() => null))?.ok === true;
  if (!ok) byId(id).textContent = chrome.i18n.getMessage("gitNotTaken");
  return ok;
}
