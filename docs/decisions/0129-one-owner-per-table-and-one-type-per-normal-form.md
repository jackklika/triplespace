# 0129. One owner per table, and one type per normal form

- **Status:** Proposed
- **Date:** 2026-12-18
- **Updated:** 2026-12-26 (A4)
- **Author:** James Hare / Claude Opus
- **Uses:** [0006](0006-log-integrity-and-erasure.md), [0024](0024-subsidiary-accounts.md), [0100](0100-email-addresses-and-verification-codes.md), [0106](0106-create-entities-grid-and-drafts.md), [0121](0121-one-encoding-of-z-base-32-and-key-ids.md)

## Context

Crate rule 13 (22 §1.2) puts SQL on `view`, `log` and `private` in the crates the crate map marks as owning each schema, and `cargo xtask sql` holds it. Ownership is by schema. Within `triplespace-projections`, which owns `view`, any module may write any table, and seven tables are written by more than one module: `view.page` by five (`pages`, `threads`, `moderation`, `files`, `generation`), `view.entity` and `view.entity_revision` by three each. A rule that spans the rows of a table, or that every writer of it must apply, therefore has no one place to live. The check reads string literals, so a statement whose table name is assembled at run time (about a dozen, such as `format!("DELETE FROM {table} …")`) is not seen.

0006 A62 (PR 508, confirmed 2026-12-18) did what this ADR generalizes, for one schema: 50 reads of `log` in five crates moved into the log store, each rooted on the partition's registry row so the hash check cannot be skipped. One gap stayed: the fragment the log store exports for other statements to join (`reads::slice`) is a `String`, and its doc leaves the hash check to the caller.

Several findings of the daily reviews were a rule that one writer or reader kept and another did not:

- 50 reads of `log` outside the log store skipped the partition's hash check (0006 A61, A62; PR 508).
- A signing key could be registered by a second actor (0024 A32; PR 508). The rule, one owner per key in a tenant, is kept by an advisory lock in Rust; the table's index on `(tenant, key_id)` is not unique.
- Erasing an upload left the file tables, which only `files` writes and `erasure` never asked (review of 2026-12-18; PR 530).

Others were two forms of one identifier compared as the same text:

- The create-entities grid matched an item by its identifier's key and the table's rows by the cells as written, so `10.1000/ABC` and `10.1000/abc` became two items (0106 A15). The fix answers `keys` from `GET /identifiers`, but `ValueKey` is turned back into a `String` at `identifier_key`, and `match_rows` falls back from a key to the raw cell in the same type.

Reading the code for this ADR found more of the second kind, untested: two user-name normalizers that disagree (`scatter_actors::normalize_name` collapses runs of spaces, `scatter_talk::normalize_user` does not, and the talk importer uses the second); 82 hand-written swaps of spaces and underscores in titles across 20 crates, and 11 hand-written first-letter capitalizers; an email address's key returned as a second `String` beside the address (`triplespace_accounts::email::parse`); and 33 key IDs (0121) carried as `String`. `scatter_files::FileName`, `scatter_normalize::ValueKey` and `EntityId` already do it the other way: a private field and one normalizing constructor.

### Direction

James's question, after the daily review of 2026-12-18: **"Are there architectural changes you would make that would prevent these kinds of leaks and gaps?"** To the four changes proposed in reply, of which this is the fourth: **"Draft the ADRs"**.

## Decision

### 1. Each table has one owning module (extends 0118 §4)

*Current text: [22](../architecture/22-crates-and-stack.md) §1.2.*

### 2. Each normal form has one type (extends 0005 §3)

*Current text: [22](../architecture/22-crates-and-stack.md) §1.2.*

## Alternatives considered

- **Ownership by crate.** Split `triplespace-projections` into a crate per group of tables. It would make the boundary a compile-time one, at the cost of a crate-map change for each group and dependency cycles among the projections, which read across each other's tables. A module boundary checked by `xtask` gets the one writer without moving code between crates.
- **A lint on string comparison.** Flag `==` between `String`s named like identifiers. Too noisy to fail on, and it says nothing about which normalizer is the right one.

## Consequences

- **A rule about a table has one home,** its owner, and a cross-row rule is a constraint where the database can state one. The signing key's one owner becomes a unique index rather than a lock.
- **The owner is where 0126's handlers live,** so a table's erasure is written by the module that knows the table.
- **A raw value cannot be compared with a normalized one,** and two normalizers of one identifier cannot both exist, since each type has one constructor.
- **Cost.** Ownership: the seven tables with several writing modules move their writes into the owner (most of it `view.page`), and `xtask sql` learns the `owner` field and the write verbs. Types: titles are the largest piece, 82 swaps across 20 crates, and wait on the title normalizer `scatter-titles` does not have yet; user names, email keys, identifier keys and key IDs are each small.
- **Migration.** By table and by type, each landing alone. The check's list of writes outside an owner, like `sql-remaining.toml`, only shrinks.
- **PR 530, now merged, is untouched.** Its file-table handler is already in `files`, the tables' one writer.

## Open questions

- **Q1. Where a table's owner is declared.** *Settled by A3.*
- **Q2. Which user-name normalizer is right.** *Settled by A3.*

## References

- 0006 A62, 0024 A32, 0106 A15, and PRs 508 and 530.

## Amendment log

### A1. `EmailKey` is built

- **Date:** 2026-12-22
- **Source:** Direct: Claude, while building 0129 §2, 2026-12-22; unconfirmed
- **Change:** corrects §2
- **Summary:** `EmailKey` is built in `triplespace-accounts`' `email` module: a private field, `parse` as its one maker, and `private.email.address_key` read into it by that module alone, so the functions that take a key no longer take a `&str`. 22 §1.2 rule 14 listed it as not built. One call was made: the type passes its text to a statement through `as_str` rather than implementing the driver's `ToSql`, so that it cannot be bound where a column holds an address as written. `UserName`, `Title` and `KeyId` remain. Chapter text: 22 §1.2.

Replaced text: 22 §1.2.

### A2. `UserName` is built, and the talk parser's normalizer is left

- **Date:** 2026-12-22
- **Source:** Direct: Claude, while building 0129 §2, 2026-12-22; unconfirmed
- **Change:** extends §2
- **Summary:** `UserName` is built in `scatter-actors`: a private field and `UserName::normalize` as its one maker, which is `normalize_name` as it was, and that function is removed, so every caller in the accounts, ingest, API and CLI crates makes a `UserName`. Two calls were made. The type goes no further than the normalizer's callers: it is taken apart with `as_str` or `into_string` where a name enters a statement, a record or a response, and the functions around it still pass a `String`, so a normalized name and a raw one are told apart only where one is made. And `scatter_talk::normalize_user` is left as it is, because making it `UserName` needs a dependency of `scatter-talk` on `scatter-actors`, which brings `oxrdf` and `ed25519-dalek` to a parser, and because Q2 asks which of the two is right; the alternative is to move `UserName` to a crate both can take. `Title` and `KeyId` remain. Chapter text: 22 §1.2.

Replaced text: 22 §1.2.

### A3. The owner is in the table's entry, a user's name has one normalizer, and the accounts crate reads `view` through the projections

- **Date:** 2026-12-26
- **Source:** Direct: James, design discussion of 2026-12-26
- **Change:** extends §1, §2
- **Summary:** James settled Q1 and Q2 and one question the move of statements raised. Q1: a table's owning module is named by `owner` in the table's entry of `view-tables.toml` or `private-tables.toml`, as drafted, so that one entry says who writes a table, what it holds and what an erasure does to it; a list in `crates.toml` was not taken. Q2: `UserName`'s normalizer, which collapses runs of spaces as MediaWiki's `User::getCanonicalName` does, is the one normalizer of a user's name, and the talk parser's `normalize_user` is to agree with it, so that a signature written with two spaces matches its account; A2 had left the parser's alone because `scatter-talk` does not depend on `scatter-actors`, and how the two share the function is for the build. And `triplespace-accounts`, which may hold SQL on `private` alone and held ten reads of `view` (an actor's row, its memberships and blocks, the groups, the settings), reaches them as functions of `triplespace-projections`, on which it comes to depend: the projections do not use the accounts crate, so the edge makes no cycle. Marking the accounts crate as owning those reads was not taken, since two crates would then write SQL on the same tables, nor was having every caller pass the rows in. None of the three is built. Chapter text: 22 §1.2.

### A4. The owners are named and checked, and the talk parser's normalizer agrees with `UserName`

- **Date:** 2026-12-26
- **Source:** Direct: Claude, while building 0129 §1 and §2, 2026-12-26; unconfirmed
- **Change:** extends §1, §2
- **Summary:** Every table of `view` and `private` that is written names its owner, and `cargo xtask sql` fails for an `INSERT`, `UPDATE`, `DELETE` or `TRUNCATE` on it anywhere else; the 37 writes outside an owner moved into functions of the owners, so there is no list of writes still to move. Five calls were made. An owner is written `crate::module`, the crate's name alone for its root, and a file belongs to the first module under `src/`, so a module's own submodules write its tables. The owners of the eight tables several modules wrote: `pages` for `view.page` and `view.page_link`, `entities` for `view.entity`, `revision_state` for `view.entity_revision` (which also holds a page's text revisions, so `pages` calls it), `activity` for `view.activity`, `identity` for `view.link`, `session` for `private.session`, `inbox` for `private.inbox`. `owner` is optional: `private.autoblock` and `private.ip_block` are written by nothing and name none, and a write to a table with no owner fails. The files that may write a table named at run time are a list in the check, not a registry file, and only the restore is on it: the nine other such statements, each a loop over a module's own tables, now name their tables. And the talk parser keeps a function of its own, made to collapse runs of spaces as `UserName::normalize` does, with a test in `triplespace-api-ingest` that the two agree, in place of a dependency of `scatter-talk` on `scatter-actors` or a new crate for the type. Two parts of §1 are not built: the signing key's one owner as a unique index, and a type for the `log.record` slice. `Title` and `KeyId` of §2 remain. Chapter text: 22 §1.2.

Replaced text: 22 §1.2.
