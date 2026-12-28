#!/usr/bin/env python3
"""The checks of tools/mw_roundtrip.sh (0130 §6): what a stock MediaWiki holds after importing
`triplespace mediawiki-dump`'s files, against the files.

    mw_roundtrip_check.py compare DUMP_DIR BACK.xml     the documents, page by page
    mw_roundtrip_check.py wiki DUMP_DIR API SEED.json   the wiki, through its API
    mw_roundtrip_check.py public DUMP_DIR               what pages.xml must not hold
    mw_roundtrip_check.py selection DUMP_DIR X.xml BACK.xml
                                                        an export of some pages, by itself

`BACK.xml` is that wiki's own `dumpBackup.php --full`. Every finding is printed; any fails.
"""

import json
import sys
import tomllib
import xml.etree.ElementTree as ET
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NS = "{http://www.mediawiki.org/xml/export-0.11/}"
FINDINGS = []

# Models the registry marks implemented that a wiki cannot hold a page of yet, so that the
# round trip has none to show. One that turns up in an export is a finding until its line here
# goes; a new model that does not turn up is a finding until the seed makes a page of it.
NOT_YET = {
    "Scribunto": "the Module namespace is off until Lua is built (11 §1.3)",
    "wikibase-lexeme": "local lexemes are not built (0066)",
    "EntitySchema": "local schemas are not built (0064)",
    "wikibase-mediainfo": "page statements are not built, and no file is seeded (0065)",
}
# Pages of these are in the export as what they became: the model of the page they are part of.
PART_OF = {"triplespace-thread": "triplespace-talk"}


def finding(text):
    FINDINGS.append(text)


def read(path):
    """The pages of an export: title to its revisions, oldest first."""
    pages = {}
    for _, page in ET.iterparse(path):
        if page.tag != f"{NS}page":
            continue
        t = lambda e, tag: (e.findtext(f"{NS}{tag}") if e is not None else None)
        revs = []
        for r in page.findall(f"{NS}revision"):
            who = r.find(f"{NS}contributor")
            text = r.find(f"{NS}text")
            hidden = {e.tag.removeprefix(NS) for e in (who, text, r.find(f"{NS}comment"))
                      if e is not None and e.get("deleted")}
            revs.append({
                "id": int(t(r, "id")),
                "time": t(r, "timestamp"),
                "user": t(who, "username") or t(who, "ip"),
                "comment": t(r, "comment") or "",
                "minor": r.find(f"{NS}minor") is not None,
                "model": t(r, "model"),
                "format": t(r, "format"),
                "text": (text.text or "") if text is not None else "",
                "hidden": hidden,
            })
        revs.sort(key=lambda r: (r["time"], r["id"]))
        ns = int(t(page, "ns"))
        name = t(page, "title")
        # By number: the two wikis may name a namespace differently.
        pages.setdefault((ns, name.split(":", 1)[1] if ns else name), []).extend(revs)
        page.clear()
    return pages


def plain(value):
    """An entity's JSON without what Wikibase writes for itself or writes another way: hashes,
    numeric IDs, the order lists, and an empty map as a list."""
    if isinstance(value, dict):
        return {k: plain(v) for k, v in value.items()
                if k not in ("hash", "numeric-id", "snaks-order", "qualifiers-order")
                and v not in ({}, [])}
    return [plain(v) for v in value] if isinstance(value, list) else value


def same_text(a, b, model):
    if not model.startswith("wikibase-"):
        return a.rstrip() == b.rstrip()  # MediaWiki trims the end of a page, on saving
    a, b = plain(json.loads(a)), plain(json.loads(b))
    # A snak in the export says its data type, which Wikibase reads from the property.
    strip = lambda v: ({k: strip(x) for k, x in v.items() if not (k == "datatype" and "snaktype" in v)}
                       if isinstance(v, dict) else [strip(x) for x in v] if isinstance(v, list) else v)
    return strip(a) == strip(b)


def compare(dump, back_path):
    sent = read(dump / "pages.xml")
    if (dump / "restricted.xml").exists():
        for key, revs in read(dump / "restricted.xml").items():
            sent.setdefault(key, []).extend(revs)
    back = read(back_path)
    total = 0
    for key, revs in sorted(sent.items()):
        title = f"{key[0]}:{key[1]}"
        got = back.get(key)
        if got is None:
            finding(f"{title}: not on the new wiki")
            continue
        revs.sort(key=lambda r: (r["time"], r["id"]))
        if len(got) != len(revs):
            finding(f"{title}: {len(revs)} revisions exported, {len(got)} on the new wiki")
            continue
        for i, (a, b) in enumerate(zip(revs, got), 1):
            total += 1
            at = f"{title}, revision {i} of {len(revs)}"
            for field in ("time", "minor", "model", "format", "comment", "hidden"):
                if a[field] != b[field]:
                    finding(f"{at}: {field} {a[field]!r} became {b[field]!r}")
            # The importer marks an author it has no account for: `imported>Alice`.
            if a["user"] and b["user"] not in (a["user"], f"imported>{a['user']}"):
                finding(f"{at}: by {a['user']!r}, became {b['user']!r}")
            if "text" not in a["hidden"] and not same_text(a["text"], b["text"], a["model"]):
                finding(f"{at}: the text differs")
    print(f"compared {len(sent)} pages, {total} revisions")

    # Every model only Triplespace has was in there, and became what the registry says.
    registry = tomllib.loads((ROOT / "docs/registry/content-models.toml").read_text())["model"]
    manifest = json.loads((dump / "manifest.json").read_text())
    seen = {}
    for f in manifest["files"]:
        for m in f["models"]:
            seen[m["model"]] = m["written_as"]
    for m in registry:
        if m["status"] != "implemented" or m.get("retired"):
            continue
        name = PART_OF.get(m["id"], m["id"])
        if m["id"] in NOT_YET:
            if name in seen:
                finding(f"content model {m['id']}: exported now, so take it out of NOT_YET")
        elif name not in seen:
            finding(f"content model {m['id']}: no page of it was exported; seed one (tools/mw_roundtrip_seed.py)")
        elif m["id"] == name and seen[name] != m.get("mediawiki", name):
            finding(f"content model {m['id']}: written as {seen[name]}, the registry says {m.get('mediawiki', name)}")
    print("models:", ", ".join(f"{a} as {b}" if a != b else a for a, b in sorted(seen.items())))


def selection(dump, path, back_path):
    sent, back, whole = read(path), read(back_path), read(dump / "pages.xml")
    total = 0
    if "zq4713" in Path(path).read_text():
        finding("it names an item only its owner may read")
    for (ns, name), revs in sorted(sent.items()):
        title = f"{ns}:{name}"
        # A namespace the wiki does not have: the importer keeps the whole title, in the main one.
        got = back.get((ns, name)) or next(
            (v for (n, t), v in back.items() if n == 0 and t.partition(":")[2] == name), [])
        for r in revs:
            total += 1
            if not any(r["time"] == b["time"] and r["comment"] == b["comment"] and r["model"] == b["model"]
                       and same_text(r["text"], b["text"], r["model"]) for b in got):
                finding(f"{title}: the revision of {r['time']} is not on the new wiki as it was exported")
        if (ns, name) not in whole:
            finding(f"{title} is not in the whole wiki's dump: an ID given twice, differently")
    stands = [line.split("\t")[1] for line in (dump / "stand-ins.tsv").read_text().splitlines()[1:]
              if line.startswith(("WDQ42\t", "WDP31\t"))]
    for local in stands:
        if not any(name == local for _, name in sent):
            finding(f"{local} is named and not in the export")
    print(f"{Path(path).name}: compared {len(sent)} pages, {total} revisions")


def public(dump):
    text = (dump / "pages.xml").read_text()
    for needle, what in (("zq4711", "a page only its owner may read"), ("Members only", "that page's title"),
                         ("zq4712", "a deleted page"), ("zq4713", "the name of another wiki's item that only its owner may read")):
        if needle in text:
            finding(f"pages.xml holds {what} ({needle})")
    restricted = (dump / "restricted.xml").read_text()
    if "zq4711" not in restricted:
        finding("restricted.xml does not hold the restricted page")
    if "zq4713" not in restricted:
        finding("restricted.xml does not name the restricted item")
    if "zq4712" in restricted:
        finding("restricted.xml holds a deleted page")


def wiki(dump, api, seed):
    import requests
    s = requests.Session()
    get = lambda **p: s.get(f"{api}/api.php", params={"format": "json", "formatversion": "2", **p}).json()

    def post(**p):
        t = get(action="query", meta="tokens")["query"]["tokens"]["csrftoken"]
        return s.post(f"{api}/api.php", data={"format": "json", "formatversion": "2", "token": t, **p}).json()

    # Every page renders: a page whose content MediaWiki cannot read fails here, not on import.
    pages = []
    cont = {}
    for ns in get(action="query", meta="siteinfo", siprop="namespaces")["query"]["namespaces"]:
        cont = {}
        while int(ns) >= 0:
            r = get(action="query", list="allpages", apnamespace=ns, aplimit="max", **cont)
            pages += [p["title"] for p in r["query"]["allpages"]]
            cont = r.get("continue")
            if not cont:
                break
    for title in pages:
        r = get(action="parse", page=title, prop="text")
        if "error" in r:
            finding(f"{title} does not render: {r['error'].get('info')}")
    print(f"rendered {len(pages)} pages")

    # The item that used everything: its statements are Wikibase's, and lead somewhere.
    stands = dict(line.split("\t")[:2] for line in (dump / "stand-ins.tsv").read_text().splitlines()[1:])
    for foreign in ("WDQ42", "WDQ5", "WDP31", "XDP1"):
        if foreign not in stands:
            finding(f"{foreign} has no stand-in")
    entity = lambda i: get(action="wbgetentities", ids=i)["entities"][i]
    item = entity(seed["item"])
    value = lambda c: c["mainsnak"].get("datavalue", {}).get("value")
    claims = item["claims"]
    if value(claims[seed["domain"]][0]) != "example.org":
        finding(f"the domain became {value(claims[seed['domain']][0])!r}")
    if value(claims[seed["related"]][0])["id"] != stands["WDQ42"]:
        finding(f"WDQ42 became {value(claims[seed['related']][0])!r}")
    p31 = claims[stands["WDP31"]][0]
    if value(p31)["id"] != stands["WDQ5"] or seed["related"] not in p31.get("qualifiers", {}) or \
            stands["WDP31"] not in p31["references"][0]["snaks"]:
        finding(f"the statement of WDP31 became {json.dumps(p31)[:300]}")
    if entity(stands["WDQ43"])["labels"].get("en", {}).get("value") != "Restricted zq4713":
        finding("the restricted item's stand-in has no name on the new wiki")
    for foreign, local in (("WDQ42", "Q1000000042"), ("WDP31", "P1000000031")):
        if stands[foreign] != local:
            finding(f"{foreign} is {stands[foreign]}, not {local}")
    r = get(action="query", titles="Wikidata entity:Q42", redirects=1)["query"]
    if [x["to"] for x in r.get("redirects", [])] != [f"Item:{stands['WDQ42']}"]:
        finding(f"Wikidata entity:Q42 does not lead to its stand-in: {r}")
    adams = entity(stands["WDQ42"])
    if adams["labels"].get("en", {}).get("value") != "Douglas Adams":
        finding(f"WDQ42's stand-in is called {adams['labels']}")
    if [value(c)["id"] for c in adams["claims"].get(seed["related"], [])] != [seed["item"]]:
        finding("the tenant's statement about WDQ42 is not on its stand-in")
    instance_of = entity(stands["WDP31"])
    if [value(c)["id"] for c in instance_of["claims"].get(seed["related"], [])] != [seed["item"]]:
        finding("the tenant's statement about WDP31 is not on its stand-in")
    if "http://www.wikidata.org/entity/Q42" not in json.dumps(adams["claims"]):
        finding("WDQ42's stand-in does not say what it stands for")
    kinds = Counter(p.get("datatype") for p in get(action="wbgetentities", ids="|".join(
        [seed["domain"], seed["related"], stands["WDP31"]]))["entities"].values())
    if kinds != Counter({"external-id": 1, "wikibase-item": 2}):
        finding(f"data types: {kinds}")

    # And it is a wiki people can go on editing.
    t = get(action="query", meta="tokens", type="login")["query"]["tokens"]["logintoken"]
    s.post(f"{api}/api.php", data={"action": "login", "lgname": "Admin", "lgpassword": "roundtrip-admin-1234",
                                   "lgtoken": t, "format": "json"})
    for new, extra in (("item", {}), ("property", {"datatype": "string"})):
        r = post(action="wbeditentity", new=new, data=json.dumps(
            {"labels": {"en": {"language": "en", "value": f"made after the move: {new}"}}, **extra}))
        if "entity" in r and int(r["entity"]["id"][1:]) >= 1_000_000_000:
            finding(f"a new {new} is {r['entity']['id']}, among the stand-ins")
        if "entity" not in r:
            finding(f"a new {new} cannot be made: {r['error']['info']}: "
                    f"{[m.get('name') for m in r['error'].get('messages', [])]}")
    r = post(action="edit", title="Project:Notes", appendtext="\nEdited after the move.\n")
    if r.get("edit", {}).get("result") != "Success":
        finding(f"an imported page cannot be edited: {r}")


command, dump = sys.argv[1], Path(sys.argv[2])
if command == "compare":
    compare(dump, sys.argv[3])
elif command == "wiki":
    wiki(dump, sys.argv[3], json.loads(Path(sys.argv[4]).read_text()))
elif command == "selection":
    selection(dump, sys.argv[3], sys.argv[4])
elif command == "public":
    public(dump)
else:
    sys.exit(__doc__)
for f in FINDINGS[:60]:
    print(f"FINDING {f}")
if len(FINDINGS) > 60:
    print(f"... and {len(FINDINGS) - 60} more")
sys.exit(1 if FINDINGS else 0)
