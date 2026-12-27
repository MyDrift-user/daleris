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
console.log("ok");
