"""Joins the results of the popular apps into one table. Usage: table.py <folder>"""
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
order = [a["id"] for a in json.loads((pathlib.Path(__file__).parent / "popular.json").read_text(encoding="utf-8"))["apps"]]
rows = [json.loads(p.read_text(encoding="utf-8-sig")) for p in root.glob("*/app.json")]
rows.sort(key=lambda r: order.index(r["id"]))


def cell(text):
    return str(text).replace("|", "\\|").replace("\n", " ")


out = [f"# Popular apps ({rows[0]['residue'] if rows else 'no results'})", ""]
out += ["| App | Version | Setup | Recorded automatically | Result | Really left | Offered | Protected | Missed | Wrong claims | Restored the same | Checks |", "|---|---|---|---|---|---|---|---|---|---|---|---|"]
for r in rows:
    same = {True: "yes", False: "**no**", None: "-"}[r["restored"]]
    out.append("| " + " | ".join(cell(x) for x in [
        r["name"], r["version"], r["type"], r.get("automatic") or "-", r["result"], len(r["left"]), len(r["shown"]), len(r["held"]), len(r["missed"]),
        f"**{len(r['wrong'])}**" if r["wrong"] else 0, same, f"{r['passed']} of {r['passed'] + r['failed']}"]) + " |")
for r in rows:
    out += ["", f"## {r['name']}", ""]
    for title, key in [("Wrong", "wrong"), ("Missed", "missed"), ("Offered", "shown"), ("Shown as protected", "held"), ("Really left", "left"), ("Notes", "notes")]:
        out += [f"- **{title}:** {cell(x)}" for x in r[key]]
    out += [f"- **Failed check:** {cell(c['name'])}: {cell(c['detail'])}" for c in r["checks"] if c["ok"] is False]
text = "\n".join(out) + "\n"
(root / "table.md").write_text(text, encoding="utf-8")
print(text)
