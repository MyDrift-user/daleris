// Which repository an address is about. Shared by the background, the popup and the script in the pages of Git servers.

const GIT_HOSTS = { "github.com": "github", "gitlab.com": "gitlab", "codeberg.org": "forgejo" };

/** Whether Daleris does Git, and the Git servers with their kind: those Daleris knows, as it said last, and those that
 *  were recognised by a page of theirs. What Daleris says goes first. */
const gitState = async () => {
  const { git, seen } = await chrome.storage.local.get({ git: { on: false, hosts: {} }, seen: {} });
  return { on: git.on, hosts: { ...GIT_HOSTS, ...seen, ...git.hosts } };
};

/** An address that could be a repository's or something in one, on a server nobody knows yet. */
const maybeRepo = (address, hosts) => {
  const u = URL.canParse(address) ? new URL(address) : {};
  return u.protocol === "https:" && !Object.hasOwn(hosts, u.host) && /^\/[\w.-]+\/[\w.-]+/.test(u.pathname);
};

/** Which Git server a page looks like it's from. Runs in the page, and only says which of the three. */
const looksLike = () => {
  const has = (what) => !!document.querySelector(what);
  if (has(`body[data-page][class*="gl-"], meta[property="og:site_name"][content="GitLab"]`)) return "gitlab";
  // GitHub on a company's own server
  if (has(`meta[name="expected-hostname"][content="${location.hostname}"]`) && has(`meta[property="og:site_name"][content="GitHub"]`)) return "github";
  // Gitea is one too: Forgejo comes from it
  return has("html[data-theme] #navbar-logo") ? "forgejo" : null;
};

/** What stands where an owner's name would, but is a page of the site. */
const GIT_NO_OWNER = {
  github: "about accelerator account advisories apps assets auth blog codespaces collections contact copilot customer-stories dashboard discussions edu enterprise events explore features git-guides github-copilot home issues join login logos logout marketplace mcp mobile models new newsroom nonprofit notifications open-source organizations orgs partners premium-support pricing pulls readme repos resources search security sessions settings signup site sitemap solutions sponsors stars team topics trending users why-github",
  gitlab: "admin api assets dashboard explore groups help import invites jwt login oauth organizations profile projects public search snippets unsubscribes uploads user users v2",
  forgejo: "admin api assets attachments avatars captcha devtest explore ghost issues login metrics milestones new notifications org pulls raw repo repo-avatars search ssh_info swagger.v1.json user v2",
};

/** The repository an address is in: `url` without .git, and `file` when it's the page of a file or folder. Null for any
 *  other page. Only looks at the address, which is the one thing in a page that nobody can write into it. */
function repoOf(address, hosts) {
  let u;
  try {
    u = new URL(address);
  } catch {
    return null;
  }
  const kind = u.protocol === "https:" && !u.username && !u.password && Object.hasOwn(hosts, u.host) && hosts[u.host];
  if (!kind) return null;
  const parts = u.pathname.replace(/\/+$/, "").split("/").slice(1);
  let names, rest;
  if (kind === "gitlab") {
    // groups in groups, and everything about a project behind a dash
    const dash = parts.indexOf("-");
    names = dash < 0 ? parts : parts.slice(0, dash);
    rest = dash < 0 ? [] : parts.slice(dash + 1);
  } else {
    names = parts.slice(0, 2);
    rest = parts.slice(2);
  }
  if (names.length < 2 || names.length > 21 || !names.every((n) => /^[\w.-]{1,255}$/.test(n) && !/^[.-]+$/.test(n))) return null;
  if (GIT_NO_OWNER[kind].split(" ").includes(names[0].toLowerCase())) return null;
  names.push(names.pop().replace(/\.git$/i, ""));
  if (!names.at(-1) || /\.(wiki|rss|atom)$/i.test(names.at(-1))) return null;
  return { kind, url: `https://${u.host}/${names.join("/")}`, file: fileOf(kind, rest) };
}

function fileOf(kind, rest) {
  if (kind === "forgejo") rest = rest[0] === "src" && /^(branch|commit|tag)$/.test(rest[1]) ? rest.slice(1) : [];
  else if (!/^(blob|tree)$/.test(rest[0])) return null;
  // a branch with a slash in its name can't be told from a folder here: Daleris knows its branches
  try {
    const [ref, ...path] = rest.slice(1).map(decodeURIComponent);
    if (!path.length || [ref, ...path].some((p) => !p || p === "." || p === ".." || /[\\/\0-\x1f\x7f]/.test(p))) return null;
    return { ref, path: path.join("/") };
  } catch {
    return null;
  }
}

/** GitLab's groups have addresses like projects. Runs in the page. */
const isGroupPage = () => /^groups:/.test(document.body?.dataset.page || "");
