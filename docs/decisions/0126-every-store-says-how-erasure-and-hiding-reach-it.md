# 0126. Every store says how erasure and hiding reach it

- **Status:** Proposed
- **Date:** 2026-12-18
- **Updated:** 2026-12-28 (A42)
- **Author:** James Hare / Claude Opus
- **Uses:** [0013](0013-postgres-storage.md), [0023](0023-moderation.md), [0039](0039-files-and-media.md), [0119](0119-the-shared-cache-in-valkey.md)

## Context

03 §9.6 says that erasure, hiding and a visibility change reach every layer, and 01 §5.3 that the writer brings the views to what a rebuild derives, in the unit of work that appends the `erase` record. Neither says how a table or a cache added later joins that path. As built, each is joined by hand: `rederive` in `triplespace-projections`' `erasure.rs` calls a fixed sequence of functions, one written for each table someone remembered, and the moderation projection does the same for hiding. The only part that finds tables by itself is the VACUUM queue, which reads `pg_stat_xact_user_tables` for `log` and `view` and passes over `private`.

The daily reviews of 2026-12-16 to 2026-12-18 found the same gap five times, each in a table or cache the sequence did not name:

- An erasure did not purge a record's kept diff, the `d:` keys of L1 (fixed in PR 491; 0119 A10).
- Erasing an upload left `view.file`, `view.file_version` and `view.blob`, so the bytes stayed served; `files.rs` said so in its own header. Fixed by hand in PR 530 (0039 A23).
- Erasing a post's text left it on the cached talk pages that list the thread; only a whole-thread erasure reached them (fixed by hand in PR 530; 0019 A45).
- An erasure reached no `sug:` key, the suggestion lists (0119 A11).
- The erasure of an account's binding and of a link call `append_erase` directly, and so reach neither `rederive`, the purge queue nor VACUUM (`accounts.rs`, `links.rs` of `triplespace-api-ingest`).

Reading the code for this ADR found more of the same kind, untested: `ops.blob_delete` had no writer, so no byte was ever freed, until PR 530 and PR 533 (0039 A25) added one by hand; nothing queues the `file:` and `blob:{scope}:{h}` tags media responses carry, though 03 §9.6 says each erasure, hiding and takedown of a file purges them; `view.post.hidden` is written by no code; and erasure reaches none of `view.job`'s parameters, `view.report_entry`'s detail, or the `private` tables that keep a name or a reason (`private.account_request`, `private.ip_block`, `private.api_key`). Some of these may hold nothing a record's erased part held; nothing in the code says which.

0014's Consequences promise "a test runs an erasure end to end and checks every layer". The test that exists (`tests/moderation/erasure.rs`, `views()`) compares 17 hand-listed queries against a rebuild, so a table added later is not in it, and it reads no cache.

[0118](0118-enforcement-below-the-handler.md) §12 met the same shape of problem for reading, and answered it with declarations that a check compares with the database (`view-tables.toml`, `outputs.toml`) and a battery that plants markers. Neither file is written yet (registry README, *Pending allocations*), and their fields are the draft's until they are. This ADR adds the erasure and hiding columns to those declarations before they are written, and the erasure counterpart of the marker battery.

### Direction

James's question, after the daily review of 2026-12-18: **"Are there architectural changes you would make that would prevent these kinds of leaks and gaps?"** To the four changes proposed in reply, of which this is the first: **"Draft the ADRs"**.

## Decision

### 1. Every content table and output declares its erasure and hiding (extends 0118 §12)

*Current text: [03](../architecture/03-storage-caches-and-search.md) §9.9; [09](../architecture/09-security-and-moderation.md) §9.8.*

### 2. One entry point applies an erasure (extends 0006 §7)

*Current text: [01](../architecture/01-log-and-records.md) §5.3; [03](../architecture/03-storage-caches-and-search.md) §9.10.*

### 3. The erasure battery (extends 0118 §12)

*Current text: [03](../architecture/03-storage-caches-and-search.md) §9.11; [09](../architecture/09-security-and-moderation.md) §9.8.*

## Alternatives considered

- **A test per finding.** What the fixes so far have done. Each test proves the table it names; none finds the next table, which is where every finding above was.
- **Only the battery, with no declaration.** The battery finds a marker in a table nobody listed, which is its point; but it finds it after the fact, in CI, with no record of what each table is meant to do, so a reviewer cannot tell an intended `expires` from a forgotten purge. The declaration makes the intent reviewable and the battery proves it.
- **A trait implemented by every table's module.** Enforces the handler at compile time, but a table has no Rust type to hang it on until it has an owner (0129 §1), and the database, not the code, is where a new table appears first. The dispatch list checked against the migrated database catches a table whose author wrote no Rust at all.

## Consequences

- **A table or output added without saying what erasure and hiding do to it fails the build,** as one added without a read policy will under 0118 §12 rule 1. Review reads the declaration.
- **The five findings above would each have failed the battery** on the change that introduced the table or the cache, and two of them (the file tables, the binding and link erasures) would also have failed the declaration check.
- **The erasure path becomes data-driven.** `rederive` stops being a sequence to keep in order by hand; what it bumps, tags and vacuums comes from what the handlers report.
- **Cost.** The two registry files gain three fields (73 table entries across `view` and `private`, about a dozen outputs). The dispatch is a refactor of `rederive` and of the moderation projection's `apply`, with no change to what either does where it already works. The battery is the largest piece: it reuses the fixtures and the request generator of 0118 §12 rule 4 and adds a stub purge hook and a scan of every text column.
- **Migration.** In three steps, each landing alone: the declarations and their check, with a list of tables not yet declared that only shrinks; the battery, with its list of known leaks, which starts with what the reading above found and only shrinks; the dispatch, which empties the binding and link exceptions.
- **PR 530, now merged, fits without change.** Its handlers for the file tables and the talk pages become those tables' entries in the dispatch; the battery would have found both.

## Open questions

- **Q1. Where `private`'s tables are declared.** *Settled by A29.*
- **Q2. Whether `ops` is declared.** *Settled by A29.*
- **Q3. Whether erasing an upload's version reaches the page's creation record.** *Settled by A29.*
- **Q4. Whether the purge queue keeps an erased hash.** *Settled by A29.*
- **Q5. Whether the records of accounts, groups, ACLs and jobs are erased.** *Settled by A29.*
- **Q6. What is done about the outputs that erasure or hiding does not reach.** *Settled by A20.*
- **Q7. Which projection dispatches a hiding, and at which step.** *Settled by A41.*

## References

- `docs/audits/access-control-2026-12-08.md`, the reading 0118 rests on.
- The daily reviews of 2026-12-16, 2026-12-17 and 2026-12-18, and the pull requests that fixed their findings: 491, 494, 498, 508, 530.

## Amendment log

### A1. The table declarations and their check, with a list of what is not declared yet

- **Date:** 2026-12-22
- **Source:** Direct: Claude, while building 0126 §1, 2026-12-22; unconfirmed
- **Change:** extends §1
- **Summary:** `view-tables.toml` and `private-tables.toml` are written with `holds`, `erase` and `hide`, and `triplespace-db` checks them against a migrated database. Four calls were made. Each file opens with `undeclared`, the tables with no entry yet, checked both ways so that it only shrinks: the migration's first step asked for the declarations of every table at once, and what a table holds and how it is reached is a statement about privacy that is better made table by table and reviewed than written for seventy tables in one change. Two tables of `view` and four of `private` are declared. A handler is named inside the value, `erase = { rederive = "activity" }` and `hide = { flag = "moderation" }`, where the text had the word and the name apart. An entry that holds nothing must say `why` and may say neither `erase` nor `hide`. And the files follow the draft answers to Q1 and Q2: `private` has its own file, and `ops` is not declared. `view-tables.toml` has no `read` field yet (0118 §12), since the parser rejects a field it does not know and neither the reader role nor its check is built. Chapter text: 03 §9.9, 09 §9.8.

Replaced text: 03 §9.9.

### A2. The tables of a page, of a thread and of an entity's revisions are declared

- **Date:** 2026-12-22
- **Source:** Direct: Claude, while building 0126 §1, 2026-12-22; unconfirmed
- **Change:** extends §1
- **Summary:** Eleven more tables of `view` have entries: `entity_revision`, `page`, `page_text`, `page_link`, `page_category`, `redirect`, `thread`, `post`, `thread_attachment`, `talk_page` and `talk_page_thread`, each with the function that already brings it to what a rebuild would leave. Three calls were made. A handler is named for the module of `triplespace-projections` that does the work today, since §2's dispatch has no names yet; they will be renamed to its names when it is built. A table that holds only IDs, offsets and times drawn from a record's operation, such as `talk_page_thread`, is declared as holding `content` rather than nothing, because the row exists only while the record's content does and an erasure by subject must take it. And `page` and `post` are declared as hidden by a flag, as `activity` is, though every list also filters them by the viewer; an entry has one `hide`, and the stored flag is the one an erasure battery has to find set. Chapter text: 03 §9.9.

Replaced text: 03 §9.9.

### A3. The tables of an entity and of a file are declared

- **Date:** 2026-12-23
- **Source:** Direct: Claude, while building 0126 §1, 2026-12-23; unconfirmed
- **Change:** extends §1
- **Summary:** Eleven more tables of `view` have entries: `graph_state`, `entity_source`, `entity`, `term`, `identifier`, `entity_ref`, `entity_ref_delta`, `entity_ref_count`, `file`, `file_version` and `blob`, each with the function that already brings it to what a rebuild would leave. Two calls were made. The tables an entity's composition writes (`entity`, `term`, `identifier` and the three of `entity_ref`) name `entities` or `refs` as their handler, though an erasure only queues the composition and the worker writes the rows after the erasure's unit of work has committed; so does `entity_ref_count`, which the worker folds later still. §1 has `rederive` mean the erasure's own unit of work, so these seven are declared for what reaches them and are not yet what the rule asks: §2's entry point is where the composition would have to run, or the value would need a second form. And a count of referring entities is declared as holding `content`, as A2 declared a table of IDs, since the target it counts for is named by a statement. What each entry says of hiding is the mechanism the design gives the table; that every read of it filters by the viewer was not audited table by table, which is §3's battery. Chapter text: 03 §9.9.

### A4. An erasure composes the entity in its own unit of work

- **Date:** 2026-12-23
- **Source:** Direct: James, design discussion of 2026-12-23
- **Change:** extends §2; amends §1
- **Summary:** An erasure that folds an entity again composes it in the erasure's unit of work, and does not queue the composition for the worker. A3 found that the tables a composition writes were reached only when the worker ran, so that a search, a label lookup or a suggestion read between the erasure and the worker still found an erased label; the alternative, a second value in the registry for a table reached by a queue, was not taken, since §1 already promises the erasure's unit of work. `erasure::rederive` composes each entity after its states are folded and its cursor set back, and `rederive_mirror` each tenant's overlay of a mirror's entity. One call was Claude's, while building, and is unconfirmed: the composition takes the order of the tenant's graphs from the registry with the tenant's sources, as a dump's does, and not from the server's configured projection, which the erasure's functions are not handed. `entity_ref_count` is still folded by the worker from the deltas the composition appends. 0119 A13 drops the second purge of a tenant's suggestion lists, which waited for the queued composition. Chapter text: 03 §9.9, §9.10; 01 §5.3.

Replaced text: 03 §9.9.

### A5. Twelve tables of `private` that hold no part of a record are declared

- **Date:** 2026-12-23
- **Source:** Direct: Claude, while building 0126 §1, 2026-12-23; unconfirmed
- **Change:** extends §1
- **Summary:** `account_request`, `api_key`, `autoblock`, `email`, `ip_block`, `oauth_flow`, `preference`, `rate_event`, `session`, `tenant_invitation`, `upstream_login` and `watch` have entries with `holds = []` and why: each is written by the accounts service from a request and is in no record, so an erasure of a record has nothing of its own to take from them. One call was made, and it is the reading of `holds` that these entries rest on: `holds` names the parts of a record, so a table that keeps a person's data that was never in a record (an address, a watchlist, an account request's name and statement, the reason of a block on an address) holds none of them, though erasing that person's data is a question such a table still raises, which §1 does not ask. Four tables of `private` are left undeclared because each does keep something a record holds and nothing is known to bring it to what an erasure leaves: `login` (a login record's name), `binding` (a binding record's issuer and subject), `inbox` (the records a notification is about) and `name_tombstone` (the HMAC of a released name). Chapter text: 03 §9.9.

### A6. A binding and a link are erased through the entry points, and the append is private

- **Date:** 2026-12-23
- **Source:** Direct: Claude, while building 0126 §2, 2026-12-23; unconfirmed
- **Change:** extends §2
- **Summary:** `append_erase` is private to `triplespace-api-ingest`'s `erasure` module, and an account's binding and a link are erased through `erase_own_record` there, which appends the `erase` record, erases the record's three core parts and then brings the views to what a rebuild derives, with the purges and the VACUUM an edit's erasure queues; before, the two appended and erased and did nothing else, so the erased record's cached answers and its dead row versions stayed. Two calls were made. The entry point is the module, not one function: it has one function for each thing erased (a record, a subject, a thread, a mirror's entity, a service's own record), since their checks differ, and nothing outside the module can append. And `erase_own_record` applies no route's check, since the record is its holder's own to take: the partitions the erase route reaches, and the rule that a page's latest text is not erased, do not bind it. The row the service keeps for the record (`private.binding`, `view.account_link`) is still deleted by the caller, not by a handler the registry names. Chapter text: 03 §9.10.

### A7. The battery searches the stores, and an erasure recomputes the stored reports itself

- **Date:** 2026-12-23
- **Source:** Direct: Claude, while building 0126 §3, 2026-12-23; unconfirmed
- **Change:** extends §1, §2, §3
- **Summary:** An erasure that takes a page's rows, a thread's links or a talk page recomputes the stored reports' entries for every title and category those rows named, in its own unit of work, and no longer leaves them to the worker. This is A4's rule applied to `view.report_entry`: until the worker ran, Special:WantedPages and the wanted categories still listed a title that only the erased text named. Before, a page erased whole queued nothing for the reports at all, so its entries stayed until something else touched the same title, and a thread's erasure queued its keys. The first part of §3's battery found it: three tests plant an item, a page and a thread with a marker in every text, erase a comment, a content and a text, and the three subjects whole, and search every column of every table of `view`, `private` and `log`, read from `information_schema`, when the erasure answers and again after the worker has run; each marker is looked for before the erasure too, so a marker the search cannot see fails the test. Three calls were made. The recomputation costs a few statements for each title and category the erased page named, inside the erasure's transaction, which a page of many thousands of links makes slow; the alternative, queueing, leaves the titles listed until the worker runs. An attestation's actor key is not searched for, since the actor's own rows hold it, and the comparison with a rebuild stays the check of it. And `report_entry` and `report_state` are declared, the first with `hide = { flag = "reports" }` for the exclusion the report projection keeps for a reader with no account, which the worker applies after a restriction and not with it. Not built of §3: the fixtures of 09 §9.8 rule 4 and its request generator are not reused; nothing is planted through an upload, a link, an account's binding or a job; no hiding is tested; L1's values are not searched; and steps 1 and 4, the outputs, are not built. Chapter text: 03 §9.6, §9.9, §9.11, 21 §2.3.

Replaced text: 21 §2.3.

### A8. Three more writers are searched, the queues with the stores, and what an erasure leaves is named

- **Date:** 2026-12-23
- **Source:** Direct: Claude, while building 0126 §3, 2026-12-23; unconfirmed
- **Change:** extends §3
- **Summary:** The battery's search of the stores is one function of the server tests' shared module, and an upload, a link and a sign-in method are searched through it, in the tests of their own routes: a file uploaded twice loses its old version, then a comment, then its page; a link is moved to a new name and then unlinked; a sign-in method is removed. Four calls were made. The search reads `ops` with `view`, `private` and `log`, which is the draft of Q2, so that a queue that copies a part of a record is found with no declaration; no queue holds a text. It reads a byte column as hexadecimal digits as well as text, so that a hash is a marker whether it is kept as digits or as bytes, and a partition through its parent. And where an erasure is meant to leave something, the test names the columns that still hold it, and the search fails on any other column and on a named one that holds it no longer, so that what stays is written down and the list only shrinks. Three things are named so, and none is fixed here. Unlinking leaves the sign-in method the link was made through (0122 A5), whose row of `private.binding` keeps the profile's username and display name (07 §2.7); that is as decided. Erasing a first version's record leaves the upload's comment in the record that created the page, written by the same request, until that record's comment is erased too; whether one erasure should reach both is Q3. And an erased version's hash stays in `ops.blob_delete` until the job has destroyed the bytes, and in `ops.purge`, whose tag for the bytes is the hash and whose rows nothing removes; whether it should is Q4. Not built of §3: the fixtures of 09 §9.8 rule 4 and its request generator are not reused; nothing is planted through a job; no hiding is tested; L1's values are not searched; and steps 1 and 4, the outputs, are not built. Chapter text: 03 §9.11.

### A9. A link's row and a binding's go with their record, and three more tables of `private` are declared

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §1 and §2, 2026-12-24; unconfirmed
- **Change:** extends §1, §2
- **Summary:** The erasure of a link's record deletes its row of `view.account_link`, and the erasure of a binding record deletes the row of `private.binding` that points at it, each in the erasure's unit of work; the callers that deleted them (`unlinkaccount`, `DELETE /account/links`, `logins migrate`) no longer do. `account_link`, `binding`, `inbox` and `name_tombstone` have entries. Five calls were made. The handler of `private.binding` is a function of `triplespace-accounts`, which owns the schema, and it is called by the entry point of `triplespace-api-ingest`, not by `triplespace-projections`, which may not depend on the accounts service; it is called for a binding record alone, because a link is erased on a connection that may not write `private`. It finds the row by the record's partition and offset, for which `private.binding` gains an index (migration 0079). `binding` says `hide = "read-time"`, read as: only the accounts service reads a row, and only for its holder, so nobody is shown the bindings of a hidden account. `inbox` holds none of a record's parts: a row is a position, a reason and a target's ID, what it says is read from `view.activity`, and the notifier already deletes the rows delivered for an erased or hidden record, though in its own unit of work and not the erasure's. `name_tombstone` holds none either, though a keyed hash is derived from a name: it is kept on purpose when the account's records are erased, and an entry that said it held a name would have to name a handler that takes it. `login` stays undeclared, and this is a gap in what can be erased and not in the declarations: a login's record holds its private name, and no route or command erases one, so the name outlives every account the login held. Chapter text: 03 §9.9, §9.10.

### A10. A login's row goes with its record, and every table of `private` is declared

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0089 A9, 2026-12-24; unconfirmed
- **Change:** extends §1, §2
- **Summary:** `login` has its entry, so `private-tables.toml` lists nothing as undeclared. Deleting a login (0089 A9, James's decision) erases every record under its key through `erase_own_record`, and the erasure of the record its row points at, the newest, deletes the row of `private.login`, by a handler of `triplespace-accounts` called for a login record alone, as a binding's is. Two calls were made. The row goes with the newest record and stays when an older one is erased, since it indexes the newest; a rename that erases the old record (0089 A9, not built) therefore keeps the row. And `login` says `hide = "read-time"`, read as it is for `binding`: a login is in no public record and only its holder is shown it. Chapter text: 03 §9.9, §9.10.

### A11. The update stream's tables are declared, and an erasure reaches them in its unit of work

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §2, 2026-12-24; unconfirmed
- **Change:** extends §1, §2
- **Summary:** `rdf_delta` and `rdf_shown` hold an entity's public form as text and have entries naming a handler of `triplespace-rdf`; `rdf_node` and `rdf_overlay` hold a hash, an ID and positions, and say why. The handler is called by the entry points of `triplespace-api-ingest` after the re-derivation, for the entities it composed again, since `triplespace-projections` may not depend on `triplespace-rdf`; what it does is 0032 A23. Found while declaring: nothing in an erasure touched these tables, so an erased label stayed in the stream's stored rows for the retention window, and the battery could not see it, because its instance has no stream. A test of the battery now turns one on. Still found and not yet built, for the tables left undeclared: the rows of `link`, `cluster`, `cluster_member`, `different_from` and `retired` that an erased same-as or different-from change set wrote stay until a rebuild; and an entity that an erased statement was projected onto by an inverse rule is composed again by the worker, not in the erasure's unit of work. Chapter text: 03 §9.9, §9.10; 02 §6.3.

### A12. An erased link leaves the identity tables in the erasure's unit of work

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §2, 2026-12-24; unconfirmed
- **Change:** extends §1, §2
- **Summary:** The re-derivation calls the identity projection for a change set whose content was erased: the rows of `link`, `different_from` and `retired` that the record wrote are deleted, the clusters around their ends are worked out again and their members resolved. It is the code the projection already ran for an erased record on a replay, so the live views now match what a rebuild derives; before, the link and the cluster it made stayed until one. The five tables have entries. Two calls were made. IDs taken from a change set count as its content, so each table says it holds content though most rows hold no text; a mirror-derived or inferred link's `source` can hold a statement's value. And the members the recomputation reaches are resolved by the projection as they are when a link is removed by an edit, which queues them for the update stream and leaves their cache tags to that path. Still not built: an entity that an erased statement was projected onto by an inverse rule is composed again by the worker, not in the erasure's unit of work. Chapter text: 03 §9.9, §9.10.

### A13. The entities an erased statement was projected onto are composed in the erasure's unit of work

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §2, 2026-12-24; unconfirmed
- **Change:** extends §1, §2
- **Summary:** The re-derivation reads the entities an erased entity's statements are projected onto before it composes that entity again, then composes each of them, bumps its generation, queues its tag and its place in the update stream, and counts it among the entities composed again. Before, composing the source deleted its rows of `projected_statement` and only queued the targets, so a target's composed row kept the inverse statement, naming the erased entity, until a worker ran. Every target the source had is composed, not only those whose rows changed: the set is small, and it needs no second reading of what changed. `projected_statement` and `projection_rule` have entries. Chapter text: 03 §9.9, §9.10.

### A14. The battery's fixtures have a stream, a same-as and an inverse rule; an erased link's other end leaves the work queue

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §3, 2026-12-24; unconfirmed
- **Change:** extends §2, §3
- **Summary:** The battery's tenant has its update stream on, an item minted as the same thing as an entity source's item, and an inverse rule that projects the planted item's statement onto another item, so the search of every column covers the stream's tables, the identity tables and the projected statements (A11, A12, A13). The same-as's marker is the source item's number, since those tables hold IDs; a projected statement holds only the erased item's own ID, which the erase record names too and so is no marker, and the test reads the other item's composed row for it instead. The run found one thing left: working the clusters out again queues the other end of the erased link for the update stream, and that ID stayed in `ops.projection_work.key` until a worker ran. The call made: the erasure deletes, of the stream work its own transaction queued, the rows whose ID names no entity on the tenant or shared, since such an ID shows nothing in the stream. Work for an ID that does name an entity stays queued, and that entity's ID is then in a queue until the worker runs; it is an entity the tenant still holds, so its ID is not what was erased, though that it was linked is. Not planted: a mirrored provider, whose takedown is a different entry point with its own tests. Chapter text: 03 §9.10, §9.11.

### A15. An erased entity's cluster partners are composed and withdrawn with it, and the VACUUM queue is read last

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §2, 2026-12-24; unconfirmed
- **Change:** extends §2
- **Summary:** Two gaps a code review of the branch found are closed. The other members of an erased entity's identity cluster hold its fused body, so the re-derivation now counts each among the entities it composed again: it is bumped, tagged, queued for the update stream and withdrawn from it as the erased entity is, where before its rows of `rdf_delta` and `rdf_shown` kept the erased text. And the tables an erasure touches after the re-derivation (the update stream's, a page's own rows cleared with a subject) are queued for VACUUM: the queue is read again after each of those steps, where it was read once, before them. Chapter text: 03 §9.10; 01 §5.2; 02 §6.3.

Replaced text: 01 §5.2, the sentence on an erased entity's later composition.

### A16. Erasing the record that removed a link puts the link back

- **Date:** 2026-12-24
- **Source:** Direct: James, design discussion of 2026-12-24
- **Change:** extends §2
- **Summary:** When the content of a record that removed a same-as, an equivalent-property or a different-from is erased, the link or block an earlier record wrote stands again, in the erasure's unit of work: an erased record says nothing, a replay therefore keeps the earlier record's row, and the live views are to equal a replay (01 §5.3). Two alternatives were not taken: leaving the link removed, which needs the replay to learn what an erased record removed, and refusing such an erasure. Built with it: a link and its removal are records of one key, the higher-ranked of the two IDs, so the handler folds the records left under the erased record's key in their order and inserts what they say and the tables lack. A retired ID is the key of the redirect that retired it and of the whole state that brought it back, so the same fold retires it again where the state that brought it back is the record erased. One thing was left, and is Claude's call, unconfirmed: a link written by a conversion, whose record is under the foreign ID where its removal is under the local one, is not put back, though a rebuild derives it. Chapter text: 03 §9.10.

### A17. A takedown works an entity's inferred links out again, and deletes none by position

- **Date:** 2026-12-24
- **Source:** Direct: James, design discussion of 2026-12-24
- **Change:** amends §2
- **Summary:** The erasure of a mirror record no longer deletes inferred links by the record's position; it works out again the inferred links of every value the entity held, from who holds the value now. An inferred link's row holds the position of whichever record last changed who holds its value, so deleting by position on a takedown removed links between two other entities and left a stale link to the entity taken down; and a value the entity had made ambiguous in its namespace links the others once it is gone, which no deletion gives. The alternative, a row that holds the positions of both entities' records, is a change of the table and was not taken. Built with it: the entity's values are read from its shared identifier rows and from the links it is an end of, and it is left holding what the newest record under its key says, which is nothing after a takedown. A projection's reset of a partition still deletes the links by the partition, which is sound where it is used: a rebuild resets every partition before it replays any. Chapter text: 03 §9.10.

Replaced text: 03 §9.10, the sentence on a change set's rows of the identity tables, as it applied to inferred links.

### A18. Thirteen more tables of `view` are declared, and one is left that nothing writes

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §1, 2026-12-24; unconfirmed
- **Change:** extends §1
- **Summary:** The tables that an account's, a group's, a membership's, a block's, an ACL's, a set's, a signing key's, a config, a keyed mapping, a mirror's put of a keyed entity, a hold and a job's records write are declared: `actor`, `group`, `membership`, `block`, `acl`, `set_member`, `signing_key`, `registry`, `keyed_surrogate`, `keyed_map`, `mirror_hold`, `job` and `job_reject`. Each holds content, and `actor` a name too. Three calls were made. No entry point erases a record that writes any of them, so each entry names the module that applies the record and says what replaying an erased one does, and that no erasure reaches it yet; the alternative, declaring that they hold nothing, would have been untrue, and building handlers for erasures no route can ask for was left to Q5. `match_key` stays in the list of undeclared tables, since nothing writes it and an entry would have to guess what its writer will hold. And a table read by the code that applies it and not through a viewer (`registry`, `mirror_hold`) says `read-time`, the nearer of the two values, with the entry saying who reads it. Chapter text: 03 §9.9.

### A19. `outputs.toml` is drafted, with a field for what is not reached

- **Date:** 2026-12-24
- **Source:** Direct: Claude, while building 0126 §1, 2026-12-24; unconfirmed
- **Change:** extends §1
- **Summary:** The registry of outputs is written as a draft that no crate embeds: sixteen entries, each saying its audience, where it is stored, what it holds and how an erasure and a hiding reach it, from a reading of the code. Four calls were made. The list is what the code has, so a search index is two entries for its two tables, an operator's query store, an export job's files, the label cache and the web tier's cache are entries the earlier lists did not name, and feeds, sitemaps and federation, which are not built, have none. `hide` takes `purge` and `expires` as `erase` does, which 03 §9.9 already says. An entry says `stored` in words, since 0118 A4 left the field a draft. And an entry may say `gap`, what does not reach the output yet: six do, and writing them as reached, or leaving the outputs out, would have hidden what the file is for; what is done about each is Q6. The file is not embedded and no check reads it, because its fields and its list are James's to confirm first (0118 A4). Chapter text: 03 §9.9.

### A20. What is done about each output that is not reached

- **Date:** 2026-12-25
- **Source:** Direct: James, design discussion of 2026-12-25
- **Change:** extends §1
- **Summary:** Each gap the draft of `outputs.toml` records is to be closed, and one entry is not an output. An erasure withdraws the dumps that could hold its record, as 0118 A13 already has it, and starts no dump: a new one is allowed at any time and not required. A confidential `read` restriction withdraws older dumps too, which changes 0118 A6, where a restriction that is no suppression leaves them; an ordinary deletion or hiding still does, being routine and reversible. The update stream after a restriction on a namespace or a graph stays as 0118 A11 has it, a new epoch of the tenant's stream: James first answered that every member be queued, asked without A11 in front of him, and confirmed A11 once shown it, for its cost on a tenant that mirrors a large provider. The query store follows from the stream and has no rule of its own. An erasure deletes its tenant's kept export files in its unit of work, and a hiding leaves them, since the submitter could read the content when the job ran and the file expires. The cache of labels fetched from other sites is taken out of the file: it holds no part of a record of this instance. Media has the long life at a proxy only where a purge address is set, and otherwise the short `s-maxage` of other answers; a browser's day is accepted. A dump's files carry a tag naming their dump, which withdrawing queues, with the long life at a proxy only where a purge address is set and a day at most in a browser. This settles Q6. None of it is built by this entry: each is folded into its own chapter (09 §9.7, 03 §9.6) and logged in its own ADR (0118 for the dumps, 0127 for the lifetimes) by the change that builds it, and an entry of `outputs.toml` keeps its `gap` until then. Chapter text: 03 §9.9.

### A21. The dumps are withdrawn, and `withdrawn` is a value of `erase` and `hide`

- **Date:** 2026-12-25
- **Source:** Direct: Claude, while building the dump withdrawal of 0118 A13 and A24, 2026-12-25; unconfirmed
- **Change:** extends §1
- **Summary:** The first of A20's decisions is built: an erasure, a mirror's takedown and a new confidential restriction withdraw the dumps that could hold what they reach (0118 A24, A25). One call was made here. The dumps' entry of `outputs.toml` could not say how it is reached with the three values §1 gives: a dump is not rewritten from the log, not dropped through the purge queue, and not left to a ceiling. `erase` and `hide` therefore take a fourth, `withdrawn`: refused from the moment the record that reaches the output is applied, and deleted later. Calling it `purge` was the other choice and would have the word mean two mechanisms. The entry keeps a `gap` for the lifetime its files are sent with, which is A20's last decision and not built. Chapter text: 03 §9.9.

### A22. An erased entity's partners are those of its cluster before the erasure, and a takedown's are brought along

- **Date:** 2026-12-25
- **Source:** Direct: Claude, while fixing what a review of the branch found, 2026-12-25; unconfirmed
- **Change:** extends §2
- **Summary:** The partners of A15 are read before the erasure changes the cluster, and a mirror's takedown treats what it composed again as it treats the entity. A15 read the cluster after the identity tables were worked out again, so an erasure that took the link itself, which an erasure of a subject always does where the subject's own record made it, found no partner: the entities that had shown the erased content were composed by the recomputation and neither bumped, tagged nor withdrawn from the update stream, and kept the text in `rdf_delta` and in caches. The re-derivation now remembers each entity's partners before each erased link goes and counts them with the ones that are left. A former partner that names no entity is left out, as A14 takes its ID off the stream's queue: it has no rows to compose, and its ID is what the erased link said, which the erasure battery found in the work queue and the purge queue when it was not. A takedown had the same gap twice over: of what the shared re-derivation composed again (a partner of the shared view, a target of a rule) only the entity itself was composed on the tenants that overlay it, tagged for every tenant and withdrawn from the streams; and a tenant's own entity that the tenant had linked to the mirror's was not reached at all. Each shared entity is now handled as the entity is, and each tenant's partners of it, read before and after, are composed, bumped, tagged and queued on that tenant and named in the result (`Rederived::partners`) for the route to withdraw from that tenant's stream. A review of the branch found both. Chapter text: 03 §9.10.

### A23. What an erasure composes again brings its cluster, and is composed after the last source

- **Date:** 2026-12-25
- **Source:** Direct: Claude, while fixing what a review of the branch found, 2026-12-25; unconfirmed
- **Change:** extends §2
- **Summary:** An entity that an erasure composes again because a statement of the erased entity was projected onto it (A13), or because it was the erased entity's partner until the erasure (A22), brings the other members of its own cluster: each is bumped, tagged and withdrawn from the update stream with it. A15 did this for the erased entity's partners alone. A member of a cluster holds the cluster's fused body, and a statement projected onto one member is in it, so the partner of a rule's target went on being served from the caches, and kept its rows of the update stream, with the erased statement in them; the review of 2026-12-25 found it. A second fault of the same function was found with it and is closed here: a rule's target that an earlier entity of the same erasure had already composed was passed over, so where one erasure took two sources of a target, or a source and then an entity it projects onto, the target's row was written while the later source's rows were still there and kept its statement. A target is now composed for each erased entity whose statements reached it. Chapter text: 03 §9.10.

### A24. The as-built text of the registry no longer says the outputs' file is not written

- **Date:** 2026-12-25
- **Source:** Direct: Claude, while fixing what a review of the branch found, 2026-12-25; unconfirmed
- **Change:** corrects §1
- **Summary:** The as-built paragraph of 03 §9.9 says what is not built as it stands since A19: nothing reads `outputs.toml`, and the handlers' names are not compared with a dispatch. It had gone on listing the file itself, and the `purge` and `expires` values, as not built, two paragraphs above the description of the draft that holds them. No decision changes.

Replaced text: 03 §9.9, the last sentence of the first as-built paragraph.

### A25. An erasure takes the kept export files by moving an export epoch; the last of A20 is built

- **Date:** 2026-12-26
- **Source:** Direct: James, confirmed 2026-12-26; Claude's call while building what A20 decided for export files, media and dump files, 2026-12-26
- **Change:** extends §1
- **Summary:** An erasure takes its tenant's kept export files with it, by moving an epoch in its unit of work that a file is served under, and a hiding leaves them, as A20 decided. Five calls were made. (1) A20 has the erasure delete the files in its unit of work. The files are in the blob store, which no database transaction reaches, so a deletion there could neither roll back with the erasure nor be known to have happened when it commits. What the unit of work does is move the tenant's export epoch (`ops.export_epoch`); an export job reads the epoch before anything it writes from and keeps it in its finish record; and `GET /export/{id}` refuses a file whose job read another. From the erasure's commit no file from before it is served, which is what deleting them was for, and it also covers a job that was reading while the erasure ran, which a deletion at the erasure would have missed. The bytes are removed by the blob worker within seconds of an epoch moving, by each export job, and by a fetch. Queuing the keys in `ops.blob_delete` was the other choice: that queue is of hashes with no reference, and it would not have covered the job still reading. (2) An erasure of anything takes every kept file of its tenant, whether or not the file held what was erased, since which records a file holds is not kept. A submitter asks again. (3) A takedown in a mirror's partition moves an epoch that every tenant's is read with, so it takes every tenant's kept files. (4) A file of a job that finished before this was built has no epoch and is read as 0, so it is served until its tenant's first erasure. (5) `ops.export_epoch` is carried by a backup, as the other epochs are. With this, with the lifetimes of 0127 A10 and with the dump tag of 0118 A28, everything A20 decided is built but the update stream's new epoch, which 0118 A11 holds; the `gap` of the entries for the dumps, the export files and the proxy is gone from `outputs.toml`, the export files' `erase` is `withdrawn`, and two entries keep a `gap`. Chapter text: 03 §9.9, 16 §2.2, 21 §4.2.

### A26. No output has a gap left

- **Date:** 2026-12-26
- **Source:** Direct: Claude, while building 0118 A11, 2026-12-26; unconfirmed
- **Change:** extends §1
- **Summary:** With the update stream's new epoch built (0118 A11, A29), nothing A20 decided is unbuilt, and no entry of `outputs.toml` says `gap`. The stream's entry loses its `gap`. So does the query store's, on one call: its `gap` described that an operator's store holds only what the stream sends it, which A20 decided is no rule of its own, so the sentence is part of the entry's `why` and no longer a gap. The file is still a draft that no crate embeds (A19). Chapter text: 03 §9.9.

### A27. `triplespace-db` embeds and checks the outputs' file, which has no `gap` field

- **Date:** 2026-12-26
- **Source:** Direct: James, confirmed 2026-12-26; Claude's call while building §1's check of the outputs, 2026-12-26
- **Change:** extends §1
- **Summary:** `outputs.toml` is embedded by `triplespace-db` and read by `stores::outputs`, which refuses an entry that breaks §1, so the file is no longer a draft that nothing reads (A19). Four calls were made. (1) The fields and values are kept as A19 drafted them and A21 extended them: `audience`, `stored`, `holds`, `erase`, `hide`, `why`, with `purge`, `expires` and `withdrawn` beside a table's values. They are still to be confirmed under 0118 A4; embedding them makes a later change to a field a change to the parser too. (2) The field `gap` is removed and the parser refuses it. It marked an output that was not reached yet, and none is left (A26); keeping it would let an output be added without saying how it is reached, which is what §1 forbids for a table. (3) The check also refuses an erasure that is a flag or a read-time filter, since erased content must go, a hiding that is a re-derivation, and an empty handler, ceiling, place or `why`; `why` is required of every output, where a table says it only when it holds nothing. (4) Nothing holds the list against the running system: a table can be compared with the schema and an output cannot, so an output that nobody lists is for the battery of §3 to find. The handlers an entry names are not compared with a dispatch, as for the tables. Chapter text: 03 §9.9.

### A28. The handlers an entry names are held against a list of handlers

- **Date:** 2026-12-26
- **Source:** Direct: James, confirmed 2026-12-26; Claude's call while building §1's check of the handlers' names, 2026-12-26
- **Change:** extends §1
- **Summary:** A handler that a registry entry names and that does not exist is a check failure, as §1 has it, and so is a handler that no entry names. Three calls were made. (1) §1 compares the names with the dispatch of §2, which is not built: the erasure calls its handlers by name. The check is built against a list of the handlers in `triplespace-projections`' `erasure` module, with each one's crate and whether it re-derives, flags or both, which the dispatch can be built from when it is. Building the dispatch first was the other choice; it rewrites the order in which an erasure's steps run and is a change of its own. (2) A name is tied to code by its module, as 03 §9.9 has a handler's name be the module that does the work: the fifteen of `triplespace-projections` are imported by the list, which does not compile without them, and the three of the crates above it (`bindings`, `logins`, `updates`) are imported by a test of `triplespace-server`, since `triplespace-projections` cannot name a crate that depends on it. A module that exists and no longer does the work is not found by this. (3) The check covers `outputs.toml` with the two tables' files, and reads the embedded files with no database, where §1 speaks of a check run against a migrated one: nothing in it needs the schema. Chapter text: 03 §9.9.

### A29. Where the tables are declared, and what an erasure may take of a first upload, the purge queue and the records of accounts, acts, settings and jobs

- **Date:** 2026-12-26
- **Source:** Direct: James, design discussion of 2026-12-26
- **Change:** amends §1; extends §2
- **Summary:** James settled Q1 to Q5, and confirmed the fields of `outputs.toml` and its list of outputs as A27 has them (the allocation 0118 A4 left pending) and the check of handlers' names of A28 as the step before §2's dispatch. Q1: `private`'s tables stay declared in `private-tables.toml`, beside `view-tables.toml`, with no reading field. Q2: the tables of `ops` are declared too, each with what it holds and how an erasure and a hiding reach it, so that a new queue that copies a part of a record is refused when it is added and not found later by the battery; the draft had left `ops` to the battery's search, which stays. Q3: an erasure of a file's first version takes the comment of the description page's creation record with it, since one upload wrote the same words into both; nothing changes in what an upload records. Q4: a row of the purge queue is deleted once every consumer has passed it and it is older than a set age, so the hash of an erased file leaves the queue in time and the queue stops growing; the age is not chosen. Q5 has no one answer, and James asked for the thirteen tables to be taken by what they hold. An account's name and raw value leave by vanishing alone (0010 A6): the erase route refuses an actor record, and the live path is to agree with the replay. The records of an act stand whole (a block, a membership, an ACL with its set, a group, a signing key), because erasing one would change on a rebuild who is blocked, grouped or restricted, which is a moderation act of its own; an erasure may take such a record's comment, as it may any record's. A config record is erasable, and its entry falls back to the newest record that survives, live and on a rebuild alike; today's replay deletes the entry. Of a job's records, the event that carries rejected lines is erasable and its rows go with it, since they copy the data the job was fed; its start, finish and counts stand. A hold, a keyed mapping and a keyed surrogate are never erased: a hold must outlive what it holds back, and the mappings name upstream items. Claude proposed the last and James did not object; it is Claude's. Not checked when this was decided: that a comment is erasable as a part of its own for each of these kinds of record. None of Q2 to Q5 is built. Chapter text: 03 §9.9, §9.10.

Replaced text: 03 §9.9, what the as-built text said of `ops` being left to the battery.

### A30. An export that an erasure overtook deletes its own file, and an erasure in a partition no export reads takes no file

- **Date:** 2026-12-26
- **Source:** Direct: Claude, while fixing what a review of the branch found, 2026-12-26; unconfirmed
- **Change:** extends §1
- **Summary:** Two corrections to the export epoch of A25. An export job reads the epoch again once its finish record is committed, and deletes its file if an erasure moved it while the job ran: the file was refused already, but the blob worker's sweep runs when the epoch moves, which was before the file was written, so its bytes stayed until `export.keep_days`. And an erasure in a partition whose registry entry says `export = "private"` (the logins, the accounts) moves no export epoch: no export reads such a partition, and a login's erasure, which is the instance's, took every tenant's kept files for a record none of them held. A review of the branch found both. The first has no test: it needs an erasure to commit while a job runs. Chapter text: 03 §9.9.

### A31. The erase route takes an act's comment and a setting's content

- **Date:** 2026-12-26
- **Source:** Direct: Claude, while building 0126 A29, 2026-12-26; unconfirmed
- **Change:** extends §2
- **Summary:** Q5 as James settled it (A29) is built for accounts, acts and settings; jobs are A32. The erase route reaches the tenant's `actors`, `log` and `config` partitions: an actor record is refused (`ts-erase-actor`), a config record other than a group's may lose its content, and every other record may lose its comment alone (`ts-erase-act`). The registry's replay of an erased config record changes nothing, where it deleted the entry, and the erasure's handler makes the newest record of the key that has its content the entry. Six calls were made. With no parts named and a target that is not a setting, the comment is what goes, as a page record loses all but its content. "Any record's comment" is taken to mean every record of those three partitions but an account's, an `erase` record's and a link's included. A group's record is told from another config record by its key. A config record the instance set on the tenant, a template or a lock, keeps its content: a tenant's holder of `ts-erase` would otherwise lift the lock by erasing its record. A config record's attestation goes only with its content, since the entry would keep its value and read as the tenant's own. And a record whose content is `null`, which retires an entry, is erasable like any other, so that erasing it brings the retired entry back; nothing refuses that. A hold, a keyed mapping and a keyed surrogate are in partitions the route does not reach, so nothing was added for them. Found while building: the rejected lines of a job are in the event that closes it, with its status and counts, so erasing that event's content takes the finish and the counts too, and a rebuild could not derive them, where A29 has the lines erasable and the finish standing; A32 decides it. Vanishing has no route yet, so there is no live path to hold to the replay. Chapter text: 01 §5.1; 03 §9.9, §9.10.

Replaced text: 01 §5.1, what it said of other partitions and of `ts-erase-partition`; 03 §9.9, §9.10, the as-built text on a config record's replay and on Q5 being open or not built.

### A32. A job's rejected lines get a record of their own, and an erased older finish leaves its job closed

- **Date:** 2026-12-26
- **Source:** Direct: James, design discussion of 2026-12-26
- **Change:** amends §2
- **Summary:** Both ways out of A31's finding are taken. From now on a job writes its rejected lines in a record of their own, before its finish, and an erasure takes that record's content and leaves the finish, the status and the counts, which is what A29 decided. A finish written before that holds the lines with its status and counts, and nothing else would ever take its lines, so it is erasable too: its job then stays closed, with no counts and its status shown as erased. A suppressor who erases such a record loses whether the job finished or failed and how much it wrote; the records the job wrote still name it. Put to James as two options with an import of 1,000 lines, 12 rejected, one of whose match keys held a person's identifier; he chose both. Chapter text: 03 §9.10; 16 §2.2; 01 §5.1.

Replaced text: 03 §9.10, that the job part of A29 was not built; 16 §2.2, which had no record for the lines.

### A33. The lines' record is `job/rejected-lines`, the status is `erased`, and a rebuild reads an erased job event by its key

- **Date:** 2026-12-26
- **Source:** Direct: Claude, while building 0126 A32, 2026-12-26; unconfirmed
- **Change:** extends §2
- **Summary:** Five calls made while building A32. The record is a log event `job/rejected-lines` under the job's key, with `rejects` as its one parameter, in `log-events.toml`; it does not close the job. A job closed by an erased record has the status `erased`, a new value beside `closed`, which is a batch's, so that a reader can tell the two apart; the job page shows it as "Closed (record erased)". The route takes the content of a job's event only where it carries rejected lines, the lines' own record or a finish with a non-empty `rejects`, and never its attestation: a start, a failure, an interruption or a revert still stands whole. An erased event keeps only its header, so a rebuild knows it by its key, the job ID: it closes that job as `erased` where the job is still running, at the record's own time, and a finish that follows then closes it as it would have, which is the lines' record's case. The handler in the erasure's unit of work (`jobs::erased`) deletes the job's rows of `view.job_reject` and sets the same status where the erased record is the one the job's row names as its finish. Not changed, and found on the way: the feed copies a job event's parameters whole (`view.activity.params`), so `list=logevents` shows everyone the rejected lines, and a start's parameters and a failure's error, that the job page gives only to the job's actor and to holders of `ts-viewrejects` (0118 A5); an erasure does clear the row. Chapter text: 03 §9.9, §9.10; 16 §2.2.

### A34. The purge queue is pruned hourly, at thirty days, behind the consumers the server runs

- **Date:** 2026-12-27
- **Source:** Direct: Claude, while building 0126 A29, 2026-12-27; unconfirmed
- **Change:** extends §2
- **Summary:** Four calls made while building what A29 decided of the purge queue. The age is the instance setting `purge.keep_days`, 30 by default, read at each pass; 0 deletes a row as soon as every consumer has passed it. The server prunes once an hour. A consumer is one the server runs, the purge hook by its URL and L1, so that the position row of a hook that is no longer configured does not keep the queue for ever; a consumer that is behind keeps every row it has not sent, however old, since dropping one would leave a proxy holding what an erasure took. A client that polls `GET /purges` keeps its own position, which the server does not know: it has to poll within the age or purge everything it holds, and the route does not tell it that rows it never read are gone. The statement is `purges::prune`, beside the queue's one writer. `ops.purge` is not yet declared in a registry file (A29, Q2). Chapter text: 03 §9.6, §9.11.

Replaced text: 03 §9.11, that the queue's rows are never taken away and that whether they should be is open.

### A35. A first upload is known by its page's key, and its erasure answers with the creation record

- **Date:** 2026-12-27
- **Source:** Direct: Claude, while building 0126 A29, 2026-12-27; unconfirmed
- **Change:** extends §2
- **Summary:** Four calls made while building what A29 decided of a first upload. The creation record is found in the log, not in a view: of the records under the page's key, the erased upload record is the first upload and the second record, and the first is a page record appended at the same time, which is how one request wrote both. A description page created before its first upload has a comment of its own, which stays. The creation record's comment is taken by an `erase` record of its own, with the reason and authority of the first, in the same unit of work, since one `erase` record names one list of parts for all its targets. It is taken only where the erasure takes the version's comment, and only by the record route (`POST /record/{partition}/{offset}/erase`); an erasure of the page whole already takes every record. The route's answer names the record (`erased.also`: its offset and the parts it lost). Where the upload gave no `text`, the comment is the page's first text as well (12 §3.1); A36 decides that. Chapter text: 03 §9.11; 01 §5.1.

Replaced text: 03 §9.11, that erasing the version's record leaves the other's comment and that whether one erasure should reach both is open.

### A36. A first upload's erasure takes the page's first text where it is the comment

- **Date:** 2026-12-27
- **Source:** Direct: James, design discussion of 2026-12-27
- **Change:** extends §2
- **Summary:** Where the upload gave no `text`, so that its comment is the text of the description page's first revision (12 §3.1), an erasure of the first version that takes its comment takes that text with the creation record's comment: the creation record loses `text` and `comment`. James decided it when A35 reported that the same words stayed in the page's text. The text is taken only where it is the comment, word for word; a description the uploader wrote is the page's own and is erased as any revision's is. Claude, while building it, unconfirmed: the text of a page's latest revision is not taken, as no erasure takes it (`ts-erase-current`, 01 §5.1), since the page would be left with no text to show; and since a file's upload is a revision of its page that holds no text, that rule now also covers the newest record that holds the page's text, which before could be erased from under a file's page by its record's offset; the version and both comments are erased all the same, and the answer says the text stayed (`erased.also[].kept: ["text"]`), so that whoever erases knows to edit the page and erase that revision. For an upload nobody has edited since, which is the common case, that is what happens. The other choices were to refuse the whole erasure until the page is edited, which holds back the erasure of the file's bytes, or to take the latest revision's text here and nowhere else. Chapter text: 03 §9.11; 01 §5.1.

Replaced text: 03 §9.11, that where the upload gave no `text` the page's first text stays until that revision is erased.

### A37. The tables of `ops` are declared; six hold a part of a record and wait for their rows to go

- **Date:** 2026-12-27
- **Source:** Direct: Claude, while building 0126 A29, 2026-12-27; unconfirmed
- **Change:** amends §1
- **Summary:** Calls made while building what A29 decided of `ops`. The twenty tables are declared in `ops-tables.toml`, in the form of the other two files, and the check against a migrated database covers the schema. An entry has no `owner`, since one owning module per table is asked of `view` and `private` and several of these are queues that many modules add to, and the file has no `undeclared` list. A table of `ops` may say `expires` for `erase` and for `hide`, which the tables had not: a row that the work it waits for deletes and nothing an erasure does, with a setting's key or a duration where the wait has a ceiling and otherwise what ends it; no other schema's table may. Six tables are declared as holding content, each with `expires`: the job queue (a job's summary and its uploaded file, until the job ends), a follower's position (the day's open rejects, until the day's job closes), a stopped composition's error (five minutes), the purge queue (a file's hash, `purge.keep_days`), the blob deletion queue (a hash, until the object is destroyed) and the upload stash (a hash, `files.stash_ttl`). The other fourteen hold positions, counters, IDs, addresses and secrets. Three of the six have no ceiling, which is declared and not closed: an erasure of a record a running job wrote leaves the job's uploaded file and summary in the queue until the job ends, and a job that is retried reads the file again; a follower's open rejects stay until its day closes; a hash stays in the deletion queue for as long as the blob store refuses the deletion. Replaced text: 03 §9.9.

### A38. An erasure takes the file of every job of its tenant that a runner holds

- **Date:** 2026-12-27
- **Source:** Direct: Claude, while building 0126 A29, 2026-12-27; unconfirmed
- **Change:** amends §1
- **Summary:** An erasure empties, in its unit of work, the uploaded file of each job of its tenant that a runner has claimed, and a later claim of such a row fails the job in place of running it again. James asked for the gap A37 named in the job queue to be closed; how is Claude's call. A job whose runner died is run again from its file, and an import counts a revision as present by its time and hash, which an erased revision no longer has, so the second run would have written the erased text again. The run under way keeps the copy it read when it claimed the row and finishes as before. A job nobody has claimed has written nothing and keeps its file. The file is taken for any erasure in the tenant and not only for one of a record the job wrote, as an erasure takes every kept export file: which records a job has written is not kept in the queue, and the submitter can submit the file again. It is taken where the export epoch is moved, so an erasure in a partition no export reads takes none. The failed job says that its file went with an erasure. The summary in a job's parameters stays until the job ends: it is the comment the job's start record also holds, which an erasure of one of its revisions does not take. Replaced text: 03 §9.9.

### A39. Every table is declared, and a deletion the blob store keeps refusing is seen

- **Date:** 2026-12-28
- **Source:** Direct: Claude, while building 0126 §1, 2026-12-28; unconfirmed
- **Change:** amends §1
- **Summary:** Two of the three things §1 still lacked are closed, and the third is put to James. `view.match_key`, the one table with no entry, is declared as holding nothing: nothing writes it yet, it names no owner, so `cargo xtask sql` refuses a statement that writes it, and whoever builds its writer names the owner and says what its rows hold. So that such an entry cannot come to be untrue unseen, an entry of `view` or `private` that names no owner and holds a part of a record does not parse. With it, the lists of tables with no entry yet that A1 opened each file with are gone: all three were empty, the parser no longer knows the field, and a table is declared or the check fails. Of the two tables of `ops` that A37 left with no ceiling, the deletion queue can have none: a row is the erasure's own work not yet done, the object it names is in the store for as long as the row stands, and dropping the row would forget the deletion. What it lacked is that a deletion the store keeps refusing be seen, where the worker said so once on its error output: the queue is now reported with the work queues, by `GET /version` and by `triplespace worker status`, as the consumer `blob-delete`, scope by scope, with how many objects wait, how many the store has refused as often as the worker's attempt limit, which are still tried, and how long the oldest of the others has waited. It is shown to whoever is shown the other queues' lag. The other table is not closed: a follower's open rejects stay in its row until its day closes, a running follower holds them in memory as well, and the ways to close that change how a follower keeps or writes its lines, which is James's to choose. Chapter text: 03 §9.9; 12 §5.3. Replaced text: 03 §9.9, what it said of the `undeclared` lists, of `match_key` and of the two tables with no ceiling.


### A40. The erasure calls its handlers from the registry's list

- **Date:** 2026-12-28
- **Source:** Direct: Claude, while building the dispatch of 0126 §2, 2026-12-28; unconfirmed
- **Change:** amends §1, §2
- **Summary:** The dispatch of §2 is built for an erasure, and not for a hiding. `triplespace-projections`' `erasure::dispatch` calls each handler that an entry names for an erasure and whose entries hold a part the erasure took, in the order of the handler list, and nothing else calls them; every entry point of `triplespace-api-ingest` goes through one function once it has appended, which calls the dispatch and then the handlers of the crates above it. The text of §2 left these to whoever built it, and they are decided here. (1) A part went when a target, read once erased, no longer has it: `content` is the content part or a part a payload type adds, and `name` goes with the attestation. The dispatch therefore takes no list of parts, and a part an earlier erasure took makes its handlers due again, which changes nothing since each writes what a rebuild would. (2) The order is the list's: a record's own rows, then `identity`, then `revision_state`, `sources` and `entities` for every entity whose change sets lost their content, then `pages`, and `reports` last. (3) Before any handler, the dispatch reads what each target was about (the record, its page or entity, a file version) and adds the talk pages that list a thread among them, through a function the moderation projection now calls too; these are bumped and tagged whatever part went. (4) A page or thread erased whole is named to the dispatch, and the handlers of its tables take its rows; `clear_page` and `clear_thread`, which the entry points called after the re-derivation, are gone. (5) `reports` is a handler in fact: clearing a page or a thread and writing a thread's links again return the keys of the reports that listed what they took, and `reports` recomputes them once, where each of the three had recomputed its own. (6) A handler of a crate above (`bindings`, `logins`, `updates`) cannot be called from `triplespace-projections` (22 §1.2 rule 1): the dispatch names the ones that are due and the entry point calls each through a match with no catch-all arm. (7) The three reference tables (`entity_ref`, `entity_ref_delta`, `entity_ref_count`) named `refs`, a module no erasure called: they now name `entities`, whose composition writes them through `refs`' functions, and `refs` leaves the list, which has fourteen handlers of the crate and three above. (8) The VACUUM queue covers `private`, and the accounts service's role vacuums its tables (0013 A130). After the last handler the dispatch bumps every subject reported, queues the tags once, queues each entity for the update stream, moves the export epoch, takes the claimed jobs' files and queues the VACUUM, as `rederive` did in pieces. Hiding's half is not built, and cannot be as §2 words it: the handlers an entry names for a hiding run in three projections at two steps of the pipeline, and one of them on either side of a write that another step makes; which projection dispatches is Q7. Three sentences that said built things were not are corrected with this: that an output's entry does not yet say how erasure reaches it, that the erasure battery is not built, and that a first upload's erasure does not take the creation record's comment (A19, A27, A7, A35). Chapter text: 03 §9.9, §9.10; 01 §5.2, §5.3; 09 §9.8.

Replaced text: 03 §9.9; 03 §9.10; 01 §5.3; 09 §9.8.

### A41. Each projection that applies a hiding calls its own step's handlers

- **Date:** 2026-12-28
- **Source:** Direct: James, design discussion of 2026-12-28
- **Change:** amends §2
- **Summary:** A hiding is dispatched by each projection that applies it, at that projection's step. Three projections apply an `acl` record: the ACL projection at the registry step, the moderation projection at the sources step and the identity projection at the clusters step. Each calls the one dispatch with its step, and the dispatch calls, from the one list the registries are held against, the handlers that are that step's, in the list's order; no projection calls a handler itself. James chose this of the three ways Q7 put, over one dispatch in the moderation projection and over leaving a hiding as a list of names: the list becomes what is called, the order in which a hiding reaches the views stays as it was, and no handler runs after the rows it reads have changed. §2's sentence that the moderation projection calls every handler goes. Changed: 03 §9.9, §9.10.

Replaced text: 03 §9.9; 03 §9.10.

### A42. How the dispatch of a hiding calls its handlers

- **Date:** 2026-12-28
- **Source:** Direct: Claude, while building the dispatch of a hiding (0126 §2), 2026-12-28; unconfirmed
- **Change:** amends §2
- **Summary:** The dispatch of a hiding is built as A41 decides, in `triplespace-projections`' `hiding` module, and these are the calls the text left to whoever built it. (1) A handler's entry in the list says how it runs for a hiding: by a function at a step of the pipeline, or from a queue, for a handler that a worker of a crate above runs. `updates`, a module of `triplespace-rdf`, is the one of the second kind: the dispatch queues the stream's work at whichever step a handler reports an entity, through a match with no catch-all arm, and no projection queues it. (2) Every handler of the step is called for every `acl` record whose key names a target. There is no test like the erasure's `holds`: a handler decides by the kind of the target what it has to do. (3) A handler reports the subjects whose public form changed, the tags no subject carries, the entities the stream holds, and whether the tenant's visibility epoch moves or the stream begins a new epoch; the dispatch does the bumps, the epoch, the queues and the purge tags, at each step for that step's handlers. A property's restriction still bumps every entity that uses the property in the `moderation` handler, in one statement. (4) `inverse` is called once, after the ACL projection has written `view.acl` and the set's members, and is given the entities the set had before, which the projection reads as it replaces the rows. It was called on either side of that write; what it withdraws and queues is the same. (5) The members a set gained or lost are made stale by the dispatch at the registry step whatever a handler does, from the members before and after that the ACL projection gives it, as the erasure's dispatch reads each target's subjects itself. (6) `inverse` is listed before `reports`, so the registry step calls them in the order they ran in; the erasure, which calls `reports` alone of the two, still calls it last. (7) The move of the tenant's L0 epoch stays in the ACL projection: it is what writing `view.acl` and `view.set_member` owes their readers, and no entry names a handler for it. Changed: 03 §9.9, §9.10.

Replaced text: 03 §9.9; 03 §9.10.
