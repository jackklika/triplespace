#!/usr/bin/env python3
"""Fills a Triplespace wiki with one of everything only Triplespace has, for
tools/mw_roundtrip.sh: every content model the registry marks implemented that a page can be
saved with, values of its own data types, other wikis' items and properties, statements about
another wiki's item, a discussion, a page only its owner may read, a redirect and a deleted
page. Through the public API, as an editor would.

    mw_roundtrip_seed.py --api http://127.0.0.1:18380 --password-file owner.pw
"""

import argparse
import json
import sys

import requests

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--api", required=True)
p.add_argument("--user", default="Alice")
p.add_argument("--password-file", required=True)
ARGS = p.parse_args()
S = requests.Session()


def get(**params):
    return S.get(f"{ARGS.api}/w/api.php", params={"format": "json", "formatversion": "2", **params}).json()


def token(kind="csrf"):
    return get(action="query", meta="tokens", type=kind)["query"]["tokens"][f"{kind}token"]


def post(**params):
    r = S.post(f"{ARGS.api}/w/api.php",
               data={"format": "json", "formatversion": "2", "token": token(), **params}).json()
    if "error" in r:
        sys.exit(f"seed: {params.get('action')} {params.get('title') or params.get('id') or ''}: {r['error']['info']}")
    return r


def rest(path, **body):
    r = S.post(f"{ARGS.api}/w/rest.php/triplespace/v0{path}", json={"token": token(), **body})
    if not r.ok:
        sys.exit(f"seed: {path}: {r.status_code} {r.text[:300]}")
    return r.json()


def edit(title, text, model=None):
    extra = {"contentmodel": model} if model else {}
    return post(action="edit", title=title, text=text, summary=f"Write {title}", **extra)["edit"]["pageid"]


def entity(new, label, **data):
    data = {"labels": {"en": {"language": "en", "value": label}}, **data}
    return post(action="wbeditentity", new=new, data=json.dumps(data))["entity"]["id"]


def snak(prop, value):
    return {"snaktype": "value", "property": prop, "datavalue": value}


def ref(entity_type, id_):
    return {"type": "wikibase-entityid", "value": {"entity-type": entity_type, "id": id_}}


def state(id_, prop, value, **more):
    claim = {"type": "statement", "rank": "normal", "mainsnak": snak(prop, value), **more}
    post(action="wbeditentity", id=id_, data=json.dumps({"claims": [claim]}))


r = S.post(f"{ARGS.api}/w/api.php", data={
    "action": "clientlogin", "username": ARGS.user, "password": open(ARGS.password_file).read().strip(),
    "logintoken": token("login"), "loginreturnurl": f"{ARGS.api}/", "format": "json"}).json()
if r.get("clientlogin", {}).get("status") != "PASS":
    sys.exit(f"seed: login: {r}")

# Entities: a property of each type only Triplespace has a use for, and an item that uses them
# with other wikis' entities in every place a statement has for one.
domain = entity("property", "registered domain", datatype="wikibase-domain")
related = entity("property", "related item", datatype="wikibase-item")
item = entity("item", "Round trip")
state(item, domain, ref("domain", "domain:example.org"))
state(item, related, ref("item", "WDQ42"))
state(item, "WDP31", ref("item", "WDQ5"),
      qualifiers={related: [snak(related, ref("item", "WDQ42"))]},
      references=[{"snaks": {"WDP31": [snak("WDP31", ref("item", item))]}}])
state(item, "XDP1", {"type": "string", "value": "example.org"})
state("WDQ42", related, ref("item", item))
state("WDP31", related, ref("item", item))
# A keyed entity of each type, and a value that names it.
for kind, key in (("keyword", "keyword:round trip"), ("notation", "notation:osm:amenity=cafe"),
                  ("remote", "remote:wikimedia:enwiki-p12")):
    state(item, entity("property", f"a {kind}", datatype=f"wikibase-{kind}"), ref(kind, key))
    state(key, related, ref("item", item))
state("domain:example.org", related, ref("item", item))

# Pages, one of each model that is saved as text.
edit("Project:Notes", "# Notes\n\nSome *Markdown*, with ünïcödé & <angles>.\n", "markdown")
config = edit("Project:Config", "retries: 3\nhosts: [a, b]\n", "yaml")
edit("Project:Config", "retries: 4\nhosts: [a, b]\n")
edit("Project:Data", '{"a": 1}', "json")
edit("Project:Plain", "Plain text.\n", "text")
edit("Project:Sprint", '{"version": 1}', "triplespace-sprint")
edit("Table:Items", json.dumps({"version": 1, "rows": {"ids": [item, "WDQ42"]},
                                "columns": [{"field": "label", "language": "en"}]}))
edit("Board:Requests", '{"version": 1}')
edit("Scope:Items", json.dumps({"version": 1, "subjects": {"ids": [item]}}))
edit("Query:All", json.dumps({"version": 1, "sparql": "SELECT * WHERE { ?s ?p ?o } LIMIT 5"}))
edit("Template:Card/styles.css", ".card { color: red; }")
edit("Project:Uses", "[[Table:Items]] and [[Domain:example.org]]\n")
edit("Project:Old name", "#REDIRECT [[Project:Notes]]")

# A discussion with a reply, on the talk page of a page.
thread = rest("/thread", target={"kind": "page", "id": config}, subject="Retries", text="Why ''four''?")
rest(f"/thread/{thread['thread']}/post", text="It was three.")

# What must not reach the public file, and what must not be exported at all.
state(item, related, ref("item", "WDQ43"))
secret = edit("Project:Members only", "The code is zq4711.\n")
post(action="protect", title="Project:Members only", protections="read=owner", expiry="infinite")
edit("Project:Gone", "Deleted text zq4712.\n")
post(action="delete", title="Project:Gone")
print(json.dumps({"item": item, "domain": domain, "related": related}))
