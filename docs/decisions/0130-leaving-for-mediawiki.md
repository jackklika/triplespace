# 0130. A wiki can always leave for MediaWiki

- **Status:** Proposed
- **Date:** 2026-12-28
- **Updated:** 2026-12-29 (A1)
- **Author:** James Hare / Claude Opus
- **Uses:** [0017](0017-entity-id-grammar.md), [0019](0019-discussions.md), [0035](0035-adopting-a-wikibase.md), [0047](0047-special-pages.md), [0103](0103-export-transfer-and-backup.md)

## Context

A wiki comes to Triplespace by adoption ([0035](0035-adopting-a-wikibase.md)) or import, and moves between instances of it by transfer ([0103](0103-export-transfer-and-backup.md)). Nothing takes a whole wiki back to MediaWiki. `Special:Export` ([0047](0047-special-pages.md) §8.1) writes MediaWiki XML, but of selected pages, over the API of a running server, and with every revision under the content model it has here.

What that XML does in a stock MediaWiki 1.43 with Wikibase was tried on 2026-12-27, one kind of content at a time. Wikitext, items, properties of Wikibase's data types and TemplateStyles sheets were imported. A page of any model only Triplespace has (`markdown`, `yaml`, `triplespace-table`, `triplespace-domain`) stopped `importDump.php` with `MWUnknownContentModelException`; an item with one statement of another wiki's property stopped it with `'XDP1' is not a valid property ID`. The importer does not go on to the next page, so one such page loses every page after it. A talk page was not exported at all.

`tools/mw_import_check.sh` was meant to prove the XML against such a wiki. It needed a container runtime, so no CI job ran it, and by 2026-12-27 it failed before it reached MediaWiki: its two sample dumps share nine revision IDs, and the second could no longer be adopted.

### Direction

James's direction of 2026-12-27:

- **"Triplespace should have a CI test to verify that a tenant's contents can be exported as a MediaWiki dump, and then that dump can be re-imported back into MediaWiki."**
- **"Triplespace-only features should gracefully degrade into something that would be available in MediaWiki or Wikibase."**
- **"Triplespace features that implement particular MediaWiki extensions, I suppose it's fair to assume that a replacement MediaWiki deployment would have that extension."**
- **"The idea is that a wiki needs to be exportable as a failsafe against Triplespace failing."**

And on the first draft, 2026-12-28:

- On stand-ins that took the tenant's next numbers: **"I wonder if it's possible to have an item namespace for each remote. Similar thing for statements attached to pages rather than entities."** §4 and §8 are the nearest thing stock Wikibase allows.
- On keeping restricted pages in a file apart, written only when asked for: **"Agreed"**.
- On `Special:Export` converting content the same way: **"Good idea"**.
- On the ranges of §4 and §8, with the number each starts at: **"ID ranges confirmed."**

### What stock Wikibase allows

Tried on MediaWiki 1.43 on 2026-12-28. An item in a second namespace is not imported: Wikibase gives each entity type one namespace, and `importDump.php` says that the model "is not supported on that page", leaves the page out and exits with success. Two entity sources that both have items are refused by its configuration. An item of the ID `WDQ42` is not an item to it. An item numbered 1,000,000,042 is, and a page of another namespace can redirect to it.

Wikibase is gaining **Federated Items** (its ADRs 33 and 36, accepted in November 2026, to be in release 1.47): a statement's value may be an item of Wikidata's by its URL, `{"entity-type": "item", "id": "http://www.wikidata.org/entity/Q42"}`. It covers Wikidata alone, values alone, and neither foreign properties nor statements about a foreign item (Q2).

## Decision

### 1. A tenant is written whole, from the database alone

*Current text: [08](../architecture/08-tenants-and-instances.md) §6.9.*

### 2. Every content model says what it is in MediaWiki (extends 0041 §3)

*Current text: [08](../architecture/08-tenants-and-instances.md) §6.10; [10](../architecture/10-pages-and-content-models.md) §4.4.*

### 3. Values Wikibase has no type for become strings

*Current text: [08](../architecture/08-tenants-and-instances.md) §6.10.*

### 4. Another wiki's entities become stand-ins, in a range and a namespace of their wiki's

*Current text: [08](../architecture/08-tenants-and-instances.md) §6.10.*

### 5. What travels beside the pages

*Current text: [08](../architecture/08-tenants-and-instances.md) §6.9.*

### 6. The round trip runs in CI

*Current text: [22](../architecture/22-crates-and-stack.md) §4.9.*

### 7. `Special:Export` writes the same form (amends 0047 §8.1)

*Current text: [21](../architecture/21-special-pages.md) §4.2.*

### 8. A page's statements become an item, in a range of their own

*Current text: [08](../architecture/08-tenants-and-instances.md) §6.10.*

## Alternatives considered

- **Change `Special:Export` instead of adding a command.** It would mend the same XML for both uses. But it needs the server, has page limits and caps, and its reader may be another Triplespace, for which a table should stay a table. It writes the same form (§7), for the pages asked for.
- **An item namespace for each other wiki.** What James asked after, and what stock Wikibase refuses. It would take an entity type for each wiki, with its own class of ID, serializer, content handler and editor, which is an extension of WikibaseLexeme's size and has the fault of the next one.
- **Stand-ins numbered after the tenant's last,** as first drafted. The new wiki's own items would go on from after them, an entity's number would depend on what else was exported, and two exports made apart would give one number to two entities.
- **A MediaWiki extension that registers Triplespace's content models.** Nothing would need to become anything else, but the wiki would leave for a MediaWiki that depends on Triplespace's code, maintained by whoever has just failed.
- **Drop a statement that names another wiki's entity, or make it a string.** A string cannot sit beside the local items of the same property, and a property of another wiki's has no ID to give. Dropping loses the statements people come to Triplespace to make.
- **The `wikibase/wikibase` container image in CI,** as in the check before this one. It needs a container runtime, and its set of extensions is not ours to choose. A source install at pinned commits needs git and PHP, and runs on a developer's machine as it does in CI.

## Consequences

- **A content model added without a form in MediaWiki fails a unit test, and one that no page of the round trip has fails CI.** The feature's author decides how it degrades, not whoever has to leave.
- **The new wiki reads as a MediaWiki, not as a copy of Triplespace.** A table is its definition, not its grid; a query is not run; a domain is a page of JSON and not an entity.
- **A stand-in is recognized by its number,** and the tenant's own numbering goes on as if there were none. Coming back by adoption would bring stand-ins back as local entities.
- **A link in a page's text, or an ID in a table's or a query's definition, is not rewritten.** `[[Item:WDQ42]]` is a red link on the new wiki.
- **An XML export from one Triplespace no longer gives another a table that is a table.** `records` does.
- **A page's restriction on reading does not survive,** which is why what has one is written apart and only when asked for.
- **`tools/mw_import_check.sh` is removed.** Its subject is covered by the round trip, whose revisions `Special:Export`'s writer makes, and by the XML tests of `triplespace-server`.
- **Cost.** One CI job of a few minutes, and a pinned MediaWiki to move on when Triplespace's reference version does.

## Open questions

- **Q1. The item of a page's statements.** §8 keeps the numbers and the namespace; what ties the item to its page is to be settled when page statements are built (0038 §2). A sitelink from the item to the page is Wikibase's own way, and what 0038 §6 already pairs a page and an item by, but it needs the new wiki to be a client of itself; *stands for*, with the page's URL, needs nothing. File pages could use WikibaseMediaInfo where it is installed, once it is shown that its entities survive the new page IDs an import gives.
- **Q2. Federated Items.** Whether, once Triplespace's reference version is 1.47 or later, a value that names an item of Wikidata's is written by its URL instead of a stand-in. The new wiki would then show it as Wikidata's, but would have to turn the feature on, and the item would have two forms: the URL as a value, a stand-in where the tenant has made statements about it.
- **Q3. Files.** The dump carries File pages and counts the files, but not their bytes. MediaWiki takes them as `<upload>` elements ([0047](0047-special-pages.md) §8.1, `files`, not built) or from a directory by `importImages.php`; the second needs only the blob store and suits large wikis better.
- **Q4. Accounts.** Authors arrive as names (`imported>Alice`). Whether to write a list of accounts, without addresses or credentials, that the new wiki could create first so that each author's edits are theirs.
- **Q5. Logs.** Protections, blocks and the deletion and move logs are not carried. MediaWiki's export has `<logitem>` for the logs, which its importer reads.

## References

- `tools/mw_roundtrip.sh`, the check of §6.
- [Leaving for MediaWiki](../guides/leaving-for-mediawiki.md), the steps.
- Wikibase's ADRs on Federated Items: [33, the MVP](https://github.com/wikimedia/mediawiki-extensions-Wikibase/blob/master/docs/adr/0033-federated_items-MVP.md), and [36, remote items as values](https://github.com/wikimedia/mediawiki-extensions-Wikibase/blob/master/docs/adr/0036-federated_items-Remote_Items_as_Values.md).

## Amendment log

### A1. The reader's file has the revisions the public's file lacks of a page both hold

- **Date:** 2026-12-29
- **Source:** Direct: Claude, while fixing a finding of the daily review of 2026-12-28, 2026-12-29; unconfirmed
- **Change:** corrects §1
- **Summary:** Of a page or an entity that `pages.xml` holds, `restricted.xml` has the revisions that file left out or wrote with a part hidden that the `--reader` account may read, and the manifest counts them. The export had left every such page out of the second file, so a revision by an account whose name is hidden was nowhere with its name, though §1 says the file holds what the account may read and the public may not. James chose that the file carry those revisions alone and not the page's whole history. The rest is Claude's: a revision is taken when the first file did not write it as this reader would have it; a talk page is still written whole in one file or the other, since its text is made of all its threads; the revision an export adds to a stand-in is written once, in the file that holds the page whole; and a part hidden by `action=revisiondelete` stays hidden in both files, because the export withholds it from every reader as every other read of a live revision does (0126 Q16), so the review's own example, a hidden revision's text, is not in the second file until that question is settled. Imported after `pages.xml`, such a revision stands in the page's history beside its revision-deleted copy. Changed: 08 §6.9.

Replaced text: 08 §6.9.
