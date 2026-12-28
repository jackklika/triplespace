#!/usr/bin/env bash
# A stock MediaWiki 1.43 with Wikibase for tools/mw_roundtrip.sh to import into: what a wiki
# that left Triplespace would run on (0130 §6). It is installed from source at pinned commits,
# over SQLite, with the extensions whose content models Triplespace implements, so that it
# needs git and PHP and neither a container runtime nor a database server.
#
#   tools/mw_target.sh SRC WIKI PORT
#
# SRC   the source, fetched there unless it is there already (about 600 MB; CI caches it)
# WIKI  a directory for this wiki, which must not exist: its settings and its database
# PORT  the port its URL names; nothing is started
#
# Prints nothing on success. Run its maintenance scripts, and its API, with
# MW_CONFIG_FILE=WIKI/LocalSettings.php in the environment. Settings put in
# WIKI/LocalSettings.triplespace.php are read last.
set -euo pipefail

src="${1:?SRC}"
wiki="${2:?WIKI}"
port="${3:?PORT}"

# REL1_43 of each, as of 2026-12-27. A bump is a deliberate change.
pins="
.                          mediawiki                             dd20aa771a1a325eba8c801a06826f993952f38f
vendor                     mediawiki-vendor                      bbf2ac176f588429cc14839aa7bbacd6c0b93f49
skins/Vector               mediawiki-skins-Vector                bc80d950b098b307c28509393bea380216e6e328
extensions/ParserFunctions mediawiki-extensions-ParserFunctions  96c3f92564fac92864a6ee02a42405e4c1fcc152
extensions/Scribunto       mediawiki-extensions-Scribunto        9c705df88877029f35b164d7d97ca17d34963198
extensions/TemplateStyles  mediawiki-extensions-TemplateStyles   406c5ed4dfd93e59ed4911f53927201e41d9c0e0
extensions/Wikibase        mediawiki-extensions-Wikibase         0d89be53532c2d4cfd474dd66c64c777c55697f5
extensions/WikibaseLexeme  mediawiki-extensions-WikibaseLexeme   5460a19428de8db5cbe39aa56658e573aab349ea
extensions/EntitySchema    mediawiki-extensions-EntitySchema     28ffdb727b81d0deb83b3c2c822594eea545d784
"
# The release's vendor set leaves out the libraries Wikibase needs. The commit REL1_43 was
# branched from has them, at the versions Wikimedia ran.
wikibase_vendor=a12d41ab9043cc128503a57ec3471fc0c3b30291

command -v php >/dev/null || { echo "mw_target: php is not installed" >&2; exit 3; }

fetch() { # DIR REPO COMMIT
	[ "$(git -C "$1" rev-parse HEAD 2>/dev/null || true)" = "$3" ] && [ -e "$1/.git" ] && return
	mkdir -p "$1"
	git -C "$1" init -q
	git -C "$1" fetch -q --depth 1 "https://github.com/wikimedia/$2" "$3"
	git -C "$1" checkout -q -f FETCH_HEAD
}
while read -r dir repo commit; do
	[ -n "$dir" ] || continue
	fetch "$src/mediawiki/$dir" "$repo" "$commit"
done <<<"$pins"
fetch "$src/wikibase-vendor" mediawiki-vendor "$wikibase_vendor"

[ -e "$wiki" ] && { echo "mw_target: $wiki exists" >&2; exit 1; }
mkdir -p "$wiki/data"
cd "$src/mediawiki"
log="$wiki/install.log"
# The installer takes a settings file named here for the wiki's own.
unset MW_CONFIG_FILE
php maintenance/run.php install --dbtype sqlite --dbpath "$wiki/data" --dbname wiki \
	--server "http://127.0.0.1:$port" --scriptpath "" --confpath "$wiki" --pass roundtrip-admin-1234 \
	--extensions ParserFunctions,Scribunto,TemplateStyles --skins Vector Target Admin >"$log" 2>&1 ||
	{ cat "$log" >&2; exit 1; }
cat >>"$wiki/LocalSettings.php" <<PHP

// tools/mw_target.sh: the libraries Wikibase needs, after the release's own.
spl_autoload_register( static function ( \$class ) {
	static \$map = null;
	\$map ??= require '$src/wikibase-vendor/composer/autoload_classmap.php';
	if ( isset( \$map[\$class] ) ) {
		require_once \$map[\$class];
	}
} );
wfLoadExtension( 'WikibaseRepository', "\$IP/extensions/Wikibase/extension-repo.json" );
require_once "\$IP/extensions/Wikibase/repo/ExampleSettings.php";
wfLoadExtension( 'WikibaseLexeme' );
wfLoadExtension( 'EntitySchema' );
\$wgScribuntoDefaultEngine = 'luastandalone';
\$wgShowExceptionDetails = true;
\$wgJobRunRate = 0;
if ( file_exists( '$wiki/LocalSettings.triplespace.php' ) ) {
	require_once '$wiki/LocalSettings.triplespace.php';
}
PHP
MW_CONFIG_FILE="$wiki/LocalSettings.php" php maintenance/run.php update --quick >>"$log" 2>&1 ||
	{ tail -n 40 "$log" >&2; exit 1; }
