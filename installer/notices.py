#!/usr/bin/env python3
"""Writes the libraries' licences into THIRD-PARTY-NOTICES.txt, below the part kept by hand.

  python3 installer/notices.py           writes them
  python3 installer/notices.py --check   fails when they aren't up to date, as after a new dependency
"""
import json, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FILE = ROOT / "THIRD-PARTY-NOTICES.txt"
MARK = "Daleris is built with these libraries.\n"
TARGETS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"]
IS_LICENCE = re.compile(r"(licen[sc]e|copying|notice|unlicense|ofl|ufl)", re.I)
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def shipped():
    """Name and version of every library in the program, on any system it's made for."""
    out = set()
    for t in TARGETS:
        for line in run("cargo", "tree", "--locked", "--workspace", "-e", "normal", "--target", t, "--prefix", "none", "-f", "{p}").splitlines():
            m = re.match(r"(\S+) v(\S+)( \(proc-macro\))?( \(\*\))?$", line)
            # one of our own has its folder behind it; a macro works for the compiler and isn't in the program
            if m and not m[3]:
                out.add((m[1], m[2]))
    return out


def texts(p):
    """The licence texts of a library: the MIT one where it can be had under that, else all it comes with."""
    base = pathlib.Path(p["manifest_path"]).parent
    skip = {"tests", "test", "benches", "examples", "target"}
    files = [f for f in sorted(base.rglob("*")) if f.is_file() and IS_LICENCE.search(f.name) and f.suffix.lower() in ("", ".txt", ".md", ".mit", ".apache", ".bsd") and not skip & set(f.relative_to(base).parts[:-1])]
    terms = p["license"] or ""
    either = " AND " not in terms
    mit = [f for f in files if "mit" in f.name.lower() and f.parent == base]
    if either and mit:
        files = mit
    found = [f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip() for f in files]
    if found:
        return found
    # one that doesn't bring its licence along, but has it where it's developed
    # and one text for a family of them, by the first word of their names
    for name in (p["name"], p["name"].split("-")[0]):
        ours = ROOT / "installer" / "licences" / f"{name}.txt"
        if ours.is_file():
            return [ours.read_text().strip()]
    if "MIT" in terms:
        who = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p["authors"]) or f"the authors of {p['name']}"
        return [f"MIT License\n\nCopyright (c) {who}\n\n{MIT}"]
    known = {t: ROOT / "installer" / "licences" / f"{t}.txt" for t in ("Apache-2.0", "BSL-1.0")}
    if terms in known:
        return [known[terms].read_text().strip()]
    sys.exit(f"{p['name']} {p['version']} ({terms}) comes without its licence: add the text here")


def made():
    want = shipped()
    packages = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    by_text = {}
    for p in packages:
        if (p["name"], p["version"]) in want:
            for t in texts(p):
                key = re.sub(r"\s+", " ", t)
                by_text.setdefault(key, (t, set()))[1].add(f"{p['name']} ({p['repository'] or 'https://crates.io/crates/' + p['name']})")
    out = [MARK]
    for t, names in sorted(by_text.values(), key=lambda v: sorted(v[1])):
        out.append("-" * 78 + "\n\n" + "\n".join(sorted(names)) + "\n\n" + t + "\n")
    return "\n".join(out)


head = FILE.read_text(encoding="utf-8").replace("\r\n", "\n").split(MARK)[0].rstrip() + "\n\n"
new = head + made()
if "--check" in sys.argv:
    if FILE.read_text(encoding="utf-8").replace("\r\n", "\n") != new:
        sys.exit("THIRD-PARTY-NOTICES.txt isn't up to date: run python3 installer/notices.py")
else:
    FILE.write_text(new, encoding="utf-8", newline="\n")
