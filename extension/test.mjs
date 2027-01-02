// node extension/test.mjs : which repository an address is about
import assert from "node:assert";
import fs from "node:fs";

const repoOf = new Function(fs.readFileSync(new URL("git.js", import.meta.url), "utf8") + "; return repoOf")();
const hosts = { "github.com": "github", "gitlab.com": "gitlab", "codeberg.org": "forgejo", "git.example.org:8443": "forgejo" };
const is = (address, url, file = null) => {
  const r = repoOf(address, hosts);
  assert.deepEqual([r?.url ?? null, r?.file ?? null], [url, file], address);
};

is("https://github.com/o/r", "https://github.com/o/r");
is("https://github.com/o/r.git/?tab=readme#x", "https://github.com/o/r");
is("https://github.com/o/settings/issues/1", "https://github.com/o/settings");
is("https://github.com/o/r/blob/main/src/a%20b.rs", "https://github.com/o/r", { ref: "main", path: "src/a b.rs" });
is("https://github.com/o/r/tree/main", "https://github.com/o/r");
is("https://gitlab.com/g/s/t/n", "https://gitlab.com/g/s/t/n");
is("https://gitlab.com/g/s/n/-/tree/v1/doc", "https://gitlab.com/g/s/n", { ref: "v1", path: "doc" });
is("https://gitlab.com/g/s/n/-/issues", "https://gitlab.com/g/s/n");
is("https://codeberg.org/o/explore/src/branch/main/d/f", "https://codeberg.org/o/explore", { ref: "main", path: "d/f" });
is("https://git.example.org:8443/o/r", "https://git.example.org:8443/o/r");

for (const none of [
  "", "about:blank", "http://github.com/o/r", "https://a:b@github.com/o/r", "https://github.com.example.org/o/r", "https://git.example.org/o/r",
  "https://github.com/", "https://github.com/o", "https://github.com//r", "https://github.com/settings/profile", "https://github.com/Topics/git",
  "https://github.com/o/r%0a", "https://github.com/o/%2e%2e%2fr", "https://github.com/o/r$(x)", "https://github.com/o/.git", "https://github.com/o/..%20",
  "https://gitlab.com/g", "https://gitlab.com/g/-/x", "https://gitlab.com/groups/g/-/issues", "https://gitlab.com/explore/projects",
  "https://codeberg.org/o/-/packages", "https://codeberg.org/o/r.wiki", "https://codeberg.org/user/login", "https://codeberg.org/constructor",
]) is(none, null);

// a path that leads elsewhere is no file, the repository stays one
for (const bad of ["..%2f..%2fx", "a%5cb", "a%00b", "%zz", "a//b"]) is(`https://github.com/o/r/blob/main/${bad}`, "https://github.com/o/r");

// where only the browser can sign in, downloads stay with it
const heard = {}, session = {}, kept = {}, told = [];
let ran = [], marks = null, matches = [];
const event = (name) => ({ addListener: (f) => (heard[name] ??= []).push(f) });
const chrome = {
  runtime: { getURL: () => "chrome-extension://x/", onInstalled: event("installed"), onStartup: event("startup"), onMessage: event("message"), sendNativeMessage: async (_, m) => (told.push(m), { ok: true, id: "1", hosts: "codeberg.org=forgejo git.other.example=other" }) },
  webRequest: { onBeforeRequest: event("request"), onHeadersReceived: event("headers") },
  storage: { local: { get: async (d) => ({ ...d, ...structuredClone(Object.fromEntries(Object.entries(kept).filter(([k]) => k in d))) }), set: async (o) => Object.assign(kept, o) }, session: { get: async (k) => ({ [k]: session[k] }), set: async (o) => Object.assign(session, o) } },
  downloads: { onDeterminingFilename: event("file"), cancel: async () => {}, search: async () => [], erase: async () => {} },
  contextMenus: { onClicked: event("menu"), update: async () => {} },
  permissions: { contains: async () => true },
  cookies: { getAll: async () => [] },
  tabs: { query: async () => [], onUpdated: event("tab") },
  scripting: { executeScript: async ({ target, func, files }) => (ran.push([target.tabId, files ? "entry" : "look"]), [{ result: func ? marks : null }]), getRegisteredContentScripts: async () => [], registerContentScripts: async ([s]) => (matches = s.matches) },
};
const code = ["common.js", "git.js", "background.js"].map((f) => fs.readFileSync(new URL(f, import.meta.url), "utf8")).join("\n");
new Function("chrome", "navigator", code)(chrome, { userAgent: "x" });
const answered = (url, statusCode, value) => heard.headers.forEach((f) => f({ url, method: "GET", statusCode, responseHeaders: value ? [{ name: "WWW-Authenticate", value }] : [] }));
answered("https://nas.example:5001/", 401, 'Basic realm="nas"');
answered("https://intranet.example/", 401, "Negotiate");
answered("https://api.example/", 401, "Bearer");
answered("https://open.example/", 200, "Basic");
const stays = (url) => Promise.race([
  new Promise((stays) => heard.file[0]({ id: 1, url, filename: "a.zip", totalBytes: 9, fileSize: 9, incognito: false }, () => stays(true))),
  new Promise((r) => setTimeout(r, 100, false)),
]);
for (const [url, browser] of [["https://nas.example:5001/a.zip", true], ["https://intranet.example/a.zip", true], ["https://nas.example/a.zip", false], ["https://api.example/a.zip", false], ["https://open.example/a.zip", false]]) {
  assert.equal(await stays(url), browser, url);
}

// a Git server is recognised by a page of its own, and only pages that could be one's are looked at
const opened = async (url, more = {}) => {
  ran = [];
  await heard.tab[0](7, { status: "complete" }, { id: 7, url, incognito: false, ...more });
  return ran.map((r) => r[1]).join();
};
const repo = "https://git.example.org:8443/o/r";
marks = "forgejo";
assert.equal(await opened(repo), "", "Git is off in Daleris");
kept.git = { on: true, hosts: {} };
for (const not of ["https://git.example.org:8443/", "https://git.example.org:8443/o", "http://git.example.org/o/r", "https://github.com/o/r", "about:blank", ""]) assert.equal(await opened(not), "", not);
assert.equal(await opened(repo, { incognito: true }), "");
marks = null;
assert.equal(await opened(repo), "look");
assert.equal(kept.seen, undefined, "nothing is kept of another site");
marks = "constructor";
assert.equal(await opened(repo), "look");
marks = "forgejo";
assert.equal(await opened(repo), "look,entry");
assert.deepEqual(kept.seen, { "git.example.org:8443": "forgejo" });
assert.ok(matches.includes("https://git.example.org/*"));
assert.equal(await opened(repo), "", "known now");
// Daleris hears of it with the first thing that's done there
told.length = 0;
await heard.menu[0]({ menuItemId: "gitClone" }, { url: repo });
assert.deepEqual(told, [{ git: "server", url: "https://git.example.org:8443/", kind: "forgejo" }, { git: "clone", url: repo + ".git" }]);
console.log("ok");
