// The entry in the menu with the clone address, on the pages of Git servers only. Runs after git.js.
//
// The page can put anything it likes in its own menu, so nothing is taken from there: what to clone is what the page's
// address says, and only a real click counts. The entry's words are closed off from the page, as they tell whether
// there's a copy on this computer.

(async () => {
  // the popup starts it too, in a page that was open before
  if (globalThis.dalerisGit) return;
  globalThis.dalerisGit = true;
  const { hosts } = await gitState();
  if (!Object.hasOwn(hosts, location.host)) return;

  const say = (message) => chrome.runtime.sendMessage(message).catch(() => null);

  let address = "";
  /** Where the page is, what Daleris says about it, and what the entry says instead for a moment. */
  let repo = null;
  let answer = null;
  let busy = null;
  /** The entry in each menu that has one. */
  const entries = new Map();

  // -------------------------------------------------------------- the menus

  /** What marks the menu, on each kind of site. Texts that people write there can't have any of it. */
  const MARK = {
    github: `li[class*="ActionList"] a[href*="/archive/"][href$=".zip"]`,
    forgejo: `[class*="clone-panel"] a.item[href*="/archive/"][href$=".zip"]`,
    gitlab: `.gl-new-dropdown-contents input[name$="_project_clone"]`,
  };

  /** The menu's part after which the entry comes, and the entry. Null if it's another repository's, or looks unknown. */
  function placeFor(mark) {
    if (repo.kind === "gitlab") {
      if (!mark.value.toLowerCase().endsWith(new URL(repo.url).pathname.slice(1).toLowerCase() + ".git")) return null;
      const menu = mark.closest(".gl-new-dropdown-contents");
      const zip = menu.querySelector(`a[href*="/-/archive/"]`) || mark;
      const last = [...menu.children].find((c) => c.contains(zip));
      return { menu, last, entry: gitlabEntry };
    }
    if (!new URL(mark.href).pathname.toLowerCase().startsWith(new URL(repo.url).pathname.toLowerCase() + "/archive/")) return null;
    const item = mark.closest("li") || mark;
    return { menu: item.parentElement, last: item.parentElement.lastElementChild, entry: () => likeItem(item) };
  }

  /** The same as the site's own item for the ZIP, with our icon and words. */
  function likeItem(item) {
    const entry = item.cloneNode(true);
    for (const e of [entry, ...entry.querySelectorAll("*")]) {
      for (const { name } of [...e.attributes]) {
        if (!/^(class|style|role|aria-hidden|data-(size|component|variant|has-description))$/.test(name)) e.removeAttribute(name);
      }
    }
    const old = entry.querySelector("svg");
    const texts = document.createTreeWalker(entry, NodeFilter.SHOW_TEXT, (t) => (t.data.trim() && !old?.contains(t) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP));
    const text = texts.nextNode();
    if (!old || !text) return null;
    const svg = icon();
    svg.setAttribute("class", (old.getAttribute("class") || "").replace("octicon-file-zip", ""));
    old.replaceWith(svg);
    const words = label();
    text.replaceWith(words.host);
    const button = entry.matches("a") ? entry : entry.querySelector("a");
    button.classList.remove("active", "selected");
    if (!button.hasAttribute("role")) button.setAttribute("role", "button");
    button.tabIndex = 0;
    button.style.cursor = "pointer";
    return { entry, button, show: words.show };
  }

  function gitlabEntry() {
    const make = (tag, classes, ...inside) => {
      const e = document.createElement(tag);
      e.className = classes;
      e.append(...inside);
      return e;
    };
    const words = label();
    const svg = icon();
    svg.setAttribute("class", "gl-icon s16");
    svg.style.marginRight = "8px";
    const inner = make("button", "gl-new-dropdown-item-content", svg, make("span", "gl-new-dropdown-item-text-wrapper", words.host));
    inner.type = "button";
    inner.tabIndex = -1;
    const button = make("li", "gl-new-dropdown-item", inner);
    button.tabIndex = 0;
    const entry = make("li", "gl-border-t gl-border-t-dropdown-divider gl-pt-2 gl-mt-2", make("ul", "gl-new-dropdown-item-group gl-mb-0 gl-list-none gl-pl-0", button));
    return { entry, button, show: words.show };
  }

  // The logo for small sizes. In plain colours, as gradients go by names the page could have too.
  function icon() {
    const make = (tag, attributes) => {
      const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
      for (const [k, v] of Object.entries(attributes)) e.setAttribute(k, v);
      return e;
    };
    const svg = make("svg", { viewBox: "0 0 256 256", width: 16, height: 16, "aria-hidden": "true" });
    const g = make("g", { transform: "translate(15 0) skewX(-5)" });
    g.append(
      make("path", { fill: "#d8911a", d: "M58 62a20 20 0 0 1 20-20h46a20 20 0 0 1 15 6.8L156 68h68a20 20 0 0 1 20 20v44H58z" }),
      make("path", { fill: "#fbc84c", d: "M84 82H224a20 20 0 0 1 20 20v98a22 22 0 0 1-22 22H58a14 14 0 0 1 0-28h18a10 10 0 0 0 0-20H22a14 14 0 0 1 0-28h54a10 10 0 0 0 0-20H60a14 14 0 0 1-13-19c4-13 18-25 37-25z" }),
      make("path", { fill: "#2380d6", d: "M94 222v-42a16 16 0 0 1 16-16h100a16 16 0 0 1 16 16v42z" }),
    );
    svg.append(g);
    return svg;
  }

  /** The words, in a part of the page its own scripts can't look into. All of them lie on one another and one is seen, so
   *  that the width doesn't tell either. */
  function label() {
    const host = document.createElement("span");
    host.style.display = "inline-grid";
    const root = host.attachShadow({ mode: "closed" });
    const all = ["gitClone", "gitOpen", "gitCloning", "gitNotTaken"].map((key) => {
      const e = document.createElement("span");
      e.textContent = chrome.i18n.getMessage(key);
      e.style.gridArea = "1 / 1";
      e.style.whiteSpace = "nowrap";
      root.append(e);
      return [key, e];
    });
    return { host, show: (now) => all.forEach(([key, e]) => (e.style.visibility = key === now ? "visible" : "hidden")) };
  }

  // -------------------------------------------------------------- keeping it there

  function draw() {
    if (!answer) {
      for (const { entry } of entries.values()) entry.remove();
      entries.clear();
      return;
    }
    // a menu that's closed may be out of the page for the time, with the entry in it
    for (const [menu, { entry }] of entries) if (!menu.contains(entry)) entries.delete(menu);
    let added = false;
    for (const mark of document.querySelectorAll(MARK[repo.kind])) {
      const place = placeFor(mark);
      if (!place || entries.has(place.menu)) continue;
      const made = place.entry();
      if (!made) continue;
      for (const type of ["click", "keydown"]) made.entry.addEventListener(type, (e) => chosen(e, made.button));
      place.last.after(made.entry);
      entries.set(place.menu, made);
      added = true;
    }
    for (const { show } of entries.values()) show(busy || (answer.have ? "gitOpen" : "gitClone"));
    // the menu has just been opened, on sites that only make it then, and the last answer may be from a while ago
    if (added) askAgain();
  }

  const askAgain = () => entries.size && answer && Date.now() - answer.when > 5000 && ask(true);

  async function ask(fresh = false) {
    const asked = repo;
    const a = await say({ git: "find", url: asked.url, fresh });
    if (asked.url !== repo?.url) return;
    answer = a?.ok ? { have: a.have === true, when: a.when } : null;
    draw();
    tellMenu();
  }

  /** The browser's right-click menu is one for all pages, so the page that's looked at says what goes there. */
  function tellMenu() {
    if (document.visibilityState !== "visible") return;
    say({ git: "menu", item: !answer ? "" : !answer.have ? "gitClone" : repo.file ? "gitCopy" : "gitOpen" });
  }

  /** These sites go from page to page without loading them anew. */
  function look() {
    if (location.href !== address) {
      address = location.href;
      const now = isGroupPage() ? null : repoOf(address, hosts);
      const other = now?.url !== repo?.url;
      repo = now;
      if (other) {
        answer = busy = null;
        if (repo) ask();
      }
      tellMenu();
    }
    draw();
  }

  async function chosen(event, button) {
    // a click a script made up isn't one
    if (!event.isTrusted) return;
    if (event.type === "keydown" && (event.target !== button || (event.key !== "Enter" && event.key !== " "))) return;
    event.preventDefault();
    event.stopPropagation();
    look();
    if (!answer || busy) return;
    const { url } = repo;
    busy = answer.have ? "gitOpen" : "gitCloning";
    draw();
    const a = await say({ git: answer.have ? "open" : "clone", url });
    if (repo?.url !== url) return;
    if (!a?.ok) busy = "gitNotTaken";
    draw();
    setTimeout(() => {
      if (repo?.url !== url) return;
      busy = null;
      ask(true);
    }, 3000);
  }

  new MutationObserver(look).observe(document.documentElement, { childList: true, subtree: true });
  document.addEventListener("visibilitychange", tellMenu);
  addEventListener("focus", () => {
    tellMenu();
    // back from Daleris perhaps
    askAgain();
  });
  look();
})();
