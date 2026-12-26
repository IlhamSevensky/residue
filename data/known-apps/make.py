#!/usr/bin/env python3
"""Makes known-apps.tsv from Winapp2.ini.

    python3 make.py path/to/Winapp2.ini > known-apps.tsv

Winapp2.ini says where apps keep files that can be cleaned. This script turns
it around: which folder belongs to which app, and what shows that the app is
installed. See README.md for the rules and the license of both files.
"""

import collections
import re
import sys

ROOTS = {
    "%localappdata%": "LOCAL",
    "%appdata%": "ROAMING",
    "%programdata%": "PROGRAMDATA",
    "%programfiles%": "PROGRAMFILES",
    "%locallowappdata%": "LOCALLOW",
}
# Longer places first, because they are inside the ones above.
DEEPER = {
    "%userprofile%\\appdata\\locallow\\": "LOCALLOW",
    "%localappdata%\\programs\\": "PROGRAMS",
}

# Folders many apps or Windows itself use. Residue skips them too; leaving them
# out here keeps the list readable.
SHARED = """
apps cache caches cef chromium common commonfiles crashdumps crashpad crashreportclient crashreports
d3dscache directx dotnet elevateddiagnostics fontconfig fontcache google gtk installer
installshield installshieldinstallationinformation internetexplorer java local locallow logs
microsoft microsoftnet mozilla msbuild nuget nvidia nvidiacorporation packagecache packages
acer amd asus atitechnologies dell gnu hewlettpackard hp intel lenovo msi realtek
programs publishers qtproject roaming squirreltemp steam sentry temp temporary tmp unity
unrealengine virtualstore webcache windows windowsapps
""".split()

# Never looked into for the folder of one app.
NOT_VENDORS = """
packages packagecache temp cache crashdumps programs microsoft microsoftgames windows
common commonfiles intel nvidiacorporation
""".split()

# Drivers and parts that other programs use, not apps that someone uninstalls.
PARTS = r"\b(drivers?|shader|sdk|framework|crash reporter)\b"

# What a folder inside an app's folder is often called: never an app.
INSIDE = """
app application applications backup backups bin browser cache caches config configuration crash
crashes crashdumps crashreports data database db default downloads dump dumps files gpucache images
install installer installers lib local locallow log logfiles logs media plugins profile profiles
program programs recent reports resources roaming saved settings storage support system temp
templates thumbnails tmp update updater updates user userdata users web webcache
""".split()

# Words that Winapp2 puts after an app's name to say what an entry cleans.
CLEANS = """
cache caches log logs temp temporary telemetry thumbnails history backup backups downloads
dumps dump crash crashes reports report files file folder folders data installer installers
installs install leftovers leftover junk recent list lists mru mrus tracks traces updates update
updater screenshots saved more old unused and & other
""".split()

Entry = collections.namedtuple("Entry", "name section detects files")


def key(s):
    return re.sub(r"[\W_]", "", s.lower())


def read(path):
    out = []
    for line in open(path, encoding="utf-8-sig"):
        line = line.rstrip("\r\n")
        title = re.match(r"\[(.*?)\s*\*?\]$", line)
        if title:
            out.append(Entry(title[1].strip(), [], [], []))
        elif "=" in line and not line.startswith(";") and out:
            k, v = line.split("=", 1)
            k = re.sub(r"\d+$", "", k)
            e = out[-1]
            if k in ("LangSecRef", "Section"):
                e.section.append(v)
            elif k in ("Detect", "DetectFile"):
                e.detects.append((k, v.split("|")[0].rstrip("\\ ")))
            elif k == "FileKey":
                e.files.append(v.split("|")[0].rstrip("\\ "))
    return out


def place(path):
    """`%AppData%\\Vendor\\App\\x` as ("ROAMING", ["Vendor", "App", "x"])."""
    low = path.lower()
    for start, root in DEEPER.items():
        if low.startswith(start):
            return root, path[len(start):].split("\\")
    first, _, rest = path.partition("\\")
    root = ROOTS.get(first.lower())
    return (root, rest.split("\\")) if root and rest else (None, [])


def usable(name):
    """A folder name that says whose it is."""
    k = key(name)
    plain = name.rstrip("*")
    if re.search(r"\.(exe|dll|log|txt|dat|ini|xml)$", plain.lower()):
        return False
    return len(k) >= 3 and "*" not in plain and "?" not in plain and (plain == name or len(k) >= 4)


def alike(a, b):
    return bool(a and b) and (a == b or (len(b) >= 4 and a.startswith(b)) or (len(a) >= 4 and b.startswith(a)))


def shorten(name):
    """`Tetherball Cache & Logs` as `Tetherball`."""
    words = name.split()
    while len(words) > 1 and re.split(r"[/&]", words[-1].lower())[0] in CLEANS:
        words.pop()
    return " ".join(words)


def app_name(entries):
    names = [e.name.split() for e in entries]
    if len(names) == 1:
        return shorten(entries[0].name)
    same = []
    for words in zip(*names):
        if len(set(w.lower() for w in words)) > 1:
            break
        same.append(words[0])
    if same and len(key(" ".join(same))) >= 3:
        return shorten(" ".join(same))
    return None


def main(path):
    groups = collections.OrderedDict()
    for e in read(path):
        windows = "3025" in e.section or re.match(r"(microsoft|windows|ms)\b", e.name.lower())
        if windows or not e.detects or re.search(PARTS, e.name.lower()):
            continue
        signs = frozenset(v.lower() for _, v in e.detects)
        groups.setdefault(signs, []).append(e)

    apps = collections.OrderedDict()
    for entries in groups.values():
        name = app_name(entries)
        if name:
            apps.setdefault(name, []).extend(entries)

    users = collections.defaultdict(set)
    for name, entries in apps.items():
        for e in entries:
            for p in e.files + [v for k, v in e.detects if k == "DetectFile"]:
                root, parts = place(p)
                if root:
                    users[key(parts[0])].add(name)

    rows = []
    for name, entries in apps.items():
        me = key(name)
        detected = [place(v) for e in entries for k, v in e.detects if k == "DetectFile"]
        exact = {(r, key(p[0])) for r, p in detected if r and len(p) == 1}
        exact2 = {(r, key(p[0]), key(p[1])) for r, p in detected if r and len(p) == 2}
        folders = collections.OrderedDict()
        for p in [p for e in entries for p in e.files] + [v for e in entries for k, v in e.detects if k == "DetectFile"]:
            root, parts = place(p)
            if not root:
                continue
            top = key(parts[0])
            if root == "LOCAL" and top == "packages" and len(parts) > 1 and re.fullmatch(r"[\w.-]+_[a-z0-9]{13}", parts[1]):
                folders["LOCAL\\Packages\\" + parts[1]] = 1
                continue
            second = parts[1] if len(parts) > 1 else ""
            sub = key(second)
            rest = me[len(top):] if me.startswith(top) else me
            nested = (
                usable(second)
                and sub not in INSIDE
                and (alike(sub, me) or alike(sub, rest) or (root, top, sub) in exact2)
            )
            own = usable(parts[0]) and top not in SHARED and len(users[top]) == 1
            if own and (alike(top, me) or (root, top) in exact) and not (nested and not alike(top, me)):
                folders["%s\\%s" % (root, parts[0])] = 1
            elif nested and top not in NOT_VENDORS and top != me:
                if usable(parts[0]):
                    folders["%s\\%s\\%s" % (root, parts[0], second)] = 1
        if not folders:
            continue
        signs = collections.OrderedDict()
        for e in entries:
            for k, v in e.detects:
                # Its data folder, or a file it once wrote, is there with or
                # without the app. Only a key or its program folder tells.
                if k == "Detect" or v.lower().startswith("%programfiles%\\"):
                    signs[v] = 1
        rows.append((name, folders, signs))

    # A folder two apps have in common is nobody's own.
    owners = collections.Counter(f.lower() for _, folders, _ in rows for f in folders)
    out = []
    for name, folders, signs in rows:
        mine = [f for f in folders if owners[f.lower()] == 1]
        if mine:
            out.append((name, ";".join(sorted(mine, key=str.lower)), ";".join(sorted(signs, key=str.lower))))
    out.sort(key=lambda r: r[0].lower())
    print("# Which folders belong to which app. Made by make.py from Winapp2.ini; see README.md.")
    print("# License: CC BY-SA 4.0. Adapted from https://github.com/MoscaDotTo/Winapp2")
    print("# app<TAB>folders<TAB>signs that it is installed")
    for r in out:
        print("\t".join(r))


if __name__ == "__main__":
    main(sys.argv[1])
