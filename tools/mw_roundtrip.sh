#!/usr/bin/env bash
# The way out (0130 §6): a Triplespace wiki written as a MediaWiki dump, and the dump imported
# into a stock MediaWiki 1.43 with Wikibase, which must then hold every page and revision and be
# a wiki that works. CI runs it on every change.
#
#   TRIPLESPACE_TEST_DATABASE_URL=postgres://… tools/mw_roundtrip.sh
#
# 1. A wiki is loaded with the Librarybase samples, and one of everything only Triplespace has
#    (mw_roundtrip_seed.py). The server is then stopped: the dump must not need it.
# 2. `triplespace mediawiki-dump` writes it out.
# 3. A MediaWiki is installed from source (mw_target.sh), and imports the files as the guide says
#    (docs/guides/leaving-for-mediawiki.md).
# 4. mw_roundtrip_check.py compares that wiki's own dump with the files, revision by revision;
#    renders every page; and makes a new item, a new property and an edit.
# 5. What Special:Export and action=query&export gave for a few of the pages is imported by itself
#    into a second MediaWiki, and named other wikis' entities as the whole dump did.
#
# Needs `cargo build -p triplespace-cli -p triplespace-server` (BIN overrides target/debug), psql,
# curl, git, PHP 8.1 or later with sqlite3, mbstring, intl and xml, and a Python 3.11 or later with
# `requests` (PYTHON overrides python3). MW_SRC names a directory that keeps MediaWiki's source
# between runs. KEEP=1 keeps the working directory and the database, and says where they are.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
bin="${BIN:-$root/target/debug}"
python="${PYTHON:-python3}"
admin="${TRIPLESPACE_TEST_DATABASE_URL:?set TRIPLESPACE_TEST_DATABASE_URL}"
db="${DB:-tsmwround_p$$}"
url="${admin%/*}/$db"
port="${PORT:-18380}"
mwport="${MW_PORT:-18480}"
for p in "$port" "$mwport"; do
	if (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null; then
		echo "port $p is in use, by another run of this script perhaps: set PORT or MW_PORT" >&2
		exit 1
	fi
done
tenant=librarybase
samples="$root/docs/samples/librarybase/dump"
work="$(mktemp -d)"
src="${MW_SRC:-$work/src}"
export TRIPLESPACE_KEY_FILE="$work/k.key"
pids=()
cleanup() {
	status=$?
	for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
	if [ "$status" -ne 0 ] && [ -f "$work/api.log" ]; then
		echo "--- API log"
		tail -n 30 "$work/api.log"
	fi
	if [ -n "${KEEP:-}" ]; then
		echo "kept: $work, database $db"
	else
		psql "$admin" -q -c "DROP DATABASE IF EXISTS $db WITH (FORCE)" >/dev/null 2>&1 || true
		rm -rf "$work"
	fi
	exit "$status"
}
trap cleanup EXIT

step() { printf '\n== %s\n' "$*"; }

step "a wiki on Triplespace (database $db)"
psql "$admin" -q -c "DROP DATABASE IF EXISTS $db WITH (FORCE)" -c "CREATE DATABASE $db" >/dev/null 2>&1
export TRIPLESPACE_DATABASE_URL="$url"
echo 'roundtrip-owner-1234' >"$work/owner.pw"
"$bin/triplespace" instance create --farm-slug scatter --tenant $tenant --base https://librarybase.org \
	--key-file "$work/k.key" --provider wikidata --provider internetdomains \
	--adopt https://librarybase.org/ \
	--owner 7 --owner-name Alice --owner-password-file "$work/owner.pw" >/dev/null
"$bin/triplespace" adopt --tenant $tenant --dump "$samples/librarybase-sample.xml.gz" \
	--source https://librarybase.org/ --version sample --frozen >/dev/null
"$bin/triplespace" import --tenant $tenant --file "$samples/librarybase-wikitext.xml.gz" \
	--source librarybase >/dev/null
"$bin/triplespace" sync --provider internetdomains \
	--dump "$root/crates/triplespace-server/tests/fixtures/internetdomains.json" \
	--version 20261001 >/dev/null
# Of Wikidata's: an item the wiki makes statements about, a property it uses, and an item it will
# let only its owner read.
cat >"$work/wikidata.json" <<'JSON'
[
{"type":"property","datatype":"wikibase-item","id":"P31","labels":{"en":{"language":"en","value":"instance of"}},"descriptions":{},"aliases":{},"claims":{},"lastrevid":10},
{"type":"item","id":"Q43","labels":{"en":{"language":"en","value":"Restricted zq4713"}},"descriptions":{},"aliases":{},"claims":{},"sitelinks":{},"lastrevid":12},
{"type":"item","id":"Q42","labels":{"en":{"language":"en","value":"Douglas Adams"}},"descriptions":{"en":{"language":"en","value":"English writer"}},"aliases":{},"claims":{},"sitelinks":{},"lastrevid":11}
]
JSON
"$bin/triplespace" sync --provider wikidata --dump "$work/wikidata.json" --version 20261001 >/dev/null

# As the roles a deployment gives it (0013 §4), not the superuser: what an export may not read
# must fail here. Later options go on after the URL's own, if it has any.
as() { case "$url" in *\?*) echo "$url&options=-crole%3D$1" ;; *) echo "$url?options=-crole%3D$1" ;; esac; }
"$bin/triplespace-server" --database "$(as ts_server)" --accounts-database "$(as ts_accounts)" \
	--notify-database "$(as ts_notify)" --listen "127.0.0.1:$port" --key-file "$work/k.key" --mode development \
	--dev-tenant $tenant --trusted-proxy 127.0.0.1 --ui off --blob-dir "$work/blobs" \
	>"$work/api.log" 2>&1 &
server=$!
pids+=("$server")
up() { curl -sf -o /dev/null "$1?action=query&meta=siteinfo&format=json"; }
for _ in $(seq 100); do up "http://127.0.0.1:$port/w/api.php" && break; sleep 0.2; done
up "http://127.0.0.1:$port/w/api.php" || { echo "the server did not come up"; exit 1; }
"$python" "$here/mw_roundtrip_seed.py" --api "http://127.0.0.1:$port" --password-file "$work/owner.pw" \
	>"$work/seed.json"
"$bin/triplespace" acl set --tenant $tenant acl:entity:WDQ43 '{"read":{"group":"owner"}}' >/dev/null
# What a reader who picks pages on Special:Export gets, talk page and another wiki's item included.
"$python" - "http://127.0.0.1:$port" "$work" <<'PY'
import json, sys, requests
api, work = sys.argv[1:]
item = json.load(open(f"{work}/seed.json"))["item"]
pages = ["Project:Notes", "Project:Config", "Project talk:Config", "Table:Items", "Domain:example.org",
         f"Item:{item}", "Item:WDQ42"]
r = requests.post(f"{api}/w/rest.php/triplespace/v0/export",
                  json={"format": "xml", "pages": pages, "history": True})
r.raise_for_status()
if r.headers["x-export-missing"] != "0":
    sys.exit(f"Special:Export left out {r.headers['x-export-missing']} of the pages asked for")
open(f"{work}/special.xml", "wb").write(r.content)
r = requests.get(f"{api}/w/api.php", params={"action": "query", "titles": "|".join(pages),
                                             "export": 1, "exportnowrap": 1})
r.raise_for_status()
open(f"{work}/query.xml", "wb").write(r.content)
PY
kill "$server"
wait "$server" 2>/dev/null || true

step "triplespace mediawiki-dump"
"$bin/triplespace" mediawiki-dump --tenant $tenant --out "$work/dump" --reader Alice
"$python" "$here/mw_roundtrip_check.py" public "$work/dump"

step "MediaWiki, from source"
"$here/mw_target.sh" "$src" "$work/wiki" "$mwport"
cp "$work/dump/LocalSettings.triplespace.php" "$work/wiki/"
export MW_CONFIG_FILE="$work/wiki/LocalSettings.php"
mw() { (cd "$src/mediawiki" && php maintenance/run.php "$@"); }

step "import"
for file in pages.xml restricted.xml; do
	mw importDump "$work/dump/$file" >"$work/import.log" 2>&1 || {
		grep -v '^#' "$work/import.log" | head -n 20
		echo "importDump.php stopped in $file"
		exit 1
	}
done
mw sql "$work/dump/after-import.sql" >/dev/null
mw runJobs --quiet >/dev/null
mw dumpBackup --full --quiet >"$work/back.xml"

step "compare"
"$python" "$here/mw_roundtrip_check.py" compare "$work/dump" "$work/back.xml"

step "the new wiki"
(cd "$src/mediawiki" && exec php -S "127.0.0.1:$mwport" -t . >"$work/php.log" 2>&1) &
pids+=($!)
for _ in $(seq 50); do up "http://127.0.0.1:$mwport/api.php" && break; sleep 0.2; done
"$python" "$here/mw_roundtrip_check.py" wiki "$work/dump" "http://127.0.0.1:$mwport" "$work/seed.json"

step "Special:Export, by itself, into a wiki with none of its namespaces"
"$here/mw_target.sh" "$src" "$work/wiki2" "$mwport"
echo "<?php \$wgWBRepoSettings['allowEntityImport'] = true;" >"$work/wiki2/LocalSettings.triplespace.php"
export MW_CONFIG_FILE="$work/wiki2/LocalSettings.php"
for file in special.xml query.xml; do
	mw importDump --no-updates "$work/$file" >"$work/import.log" 2>&1 || {
		grep -v '^#' "$work/import.log" | head -n 20
		echo "importDump.php stopped in $file"
		exit 1
	}
	mw dumpBackup --full --quiet >"$work/back2.xml"
	"$python" "$here/mw_roundtrip_check.py" selection "$work/dump" "$work/$file" "$work/back2.xml"
done

printf '\nround trip passed\n'
