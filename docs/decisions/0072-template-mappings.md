# 0072. Template mappings

- **Status:** Proposed
- **Date:** 2026-10-07
- **Updated:** 2026-12-29 (A3)
- **Author:** James Hare / Claude Opus
- **Uses:** [0004](0004-identity-clusters-and-equivalence.md), [0042](0042-template-expansion-and-parsoid.md), [0051](0051-page-redirects.md), [0053](0053-mirrored-pages.md), [0055](0055-templatestyles-templatedata-and-page-properties.md), [0071](0071-derived-statements-from-mirrored-pages.md), [0073](0073-lines-links-and-url-patterns.md)

## Context

[0038](0038-page-metadata-and-categories.md) chose categories as the first source of statements inferred from wikitext and set templates aside: its Context called inference from template calls premature, and its Q3 asked whether "a narrow, non-parsing recognition of template calls (name and parameters only) should ever feed mappings."

A wiki that uses templates as structure answers Q3. On the FamilySearch Research Wiki, every guide page opens with a call such as

```
{{CountrySidebar
|Country=Ireland
|Name=Ireland
|Type=Topic
|Topic Type=Records
|Records=Land and Property
|Content=Standardized
}}
```

and its resource lines name collections by template: `{{RecordSearch|1804886|Ireland Tithe Applotment Books, 1814-1855}}` is FamilySearch historical-records collection 1804886, and `{{FSC|185720|item|disp=…}}` is a FamilySearch Catalog entry. The parameters are already the data; nothing needs to be expanded to read them.

The extraction framework of [0071](0071-derived-statements-from-mirrored-pages.md) runs extractors over a page and writes what they derive. This ADR is the first extractor: it maps template calls to statements.

### Direction

James's direction, from the design discussion of 2026-10-07:

- **"Mapping template names/parameters/values"** is half of the simplified scope, because it is more generalizable than page-specific parsing.
- **The crates developed for this ADR and [0073](0073-lines-links-and-url-patterns.md) may later be used for the Wikipedia Citations Database**, whose citations are template calls (`{{cite web}}`, `{{cite book}}`) and links in `<ref>` tags. Not soon, but the crates should not be tied to Triplespace.

## Decision

### 1. Recognizing template calls without expanding them (settles 0038 Q3; uses 0042 §1)

*Current text: [13](../architecture/13-mirrored-pages.md) §7.1.*

### 2. The `template-mapping` config kind (extends 0015 §3)

*Current text: [13](../architecture/13-mirrored-pages.md) §7.2.*

### 3. Parsers

*Current text: [13](../architecture/13-mirrored-pages.md) §7.3.*

### 4. Value maps (extends 0015 §3)

*Current text: [13](../architecture/13-mirrored-pages.md) §7.4.*

### 5. Reports

*Current text: [21](../architecture/21-special-pages.md) §2.6.*

### 6. Drafting mappings from TemplateData and Cargo

*Current text: [13](../architecture/13-mirrored-pages.md) §7.5.*

### 7. The scanner and the extractor are separate crates (amends 0005 §2)

*Current text: [22](../architecture/22-crates-and-stack.md) §2.1, §2.3.*

### 8. The first mappings, for illustration

*Current text: [13](../architecture/13-mirrored-pages.md) §7.6.*

## Alternatives considered

- **Expanding templates and reading the output** ([0042](0042-template-expansion-and-parsoid.md)). It would also see what templates compute, but it needs the repository's templates, modules and Lua; the parameters are the data, and the expanded HTML has lost their names.
- **Cargo or Semantic MediaWiki declarations as the only mappings.** Most templates declare neither; where a template does, §6 drafts from the declaration.
- **Mapping in the template mapping's own subject rather than through value maps.** A map shared across mappings and sources keeps one curated vocabulary per wiki.

## Consequences

- **0038 Q3 is settled**: template calls feed derived statements, never page statements.
- **Template-heavy wikis become data sources without expansion**, so a tenant that has not turned expansion on ([0042](0042-template-expansion-and-parsoid.md) §2) can extract from one.
- **Coverage is curated.** Unmapped strings and unreadable values are listed, not guessed, so the vocabulary grows by review.
- **The scanner and extractor are reusable outside Triplespace,** in particular by a WCD pipeline over `{{cite …}}` templates in `<ref>` tags.
- **Test plan.** The Ireland page's `CountrySidebar` yields two statements on the guide's subject; `{{RecordSearch|1804886|…}}` twice on a page yields one subject; a call through a template redirect matches; a named parameter with surrounding spaces and a positional one keep MediaWiki's trimming; an unbalanced call is reported and the next line still scans; an unmapped `Records` value is listed with its pages; `extraction draft` on a template with TemplateData lists its parameters.

## Open questions

- **Q1. Calls whose parameters are themselves calls.** *Settled by A3.*
- **Q2. Positional parameters by TemplateData alias.** *Withdrawn: an edit on the source wiki could change what a mapping means; a draft shows the name in a comment (A3).*
- **Q3. Value maps from Wikidata.** *Settled by A3.*

## References

- [Help:Templates](https://www.mediawiki.org/wiki/Help:Templates): positional and named parameters, whitespace trimming, duplicates
- [Extension:TemplateData](https://www.mediawiki.org/wiki/Extension:TemplateData): parameter types
- [Extension:Cargo/Storing data](https://www.mediawiki.org/wiki/Extension:Cargo/Storing_data): `#cargo_declare` field types and `#cargo_store`
- FamilySearch Research Wiki pages "Mexico Colonial Records" and "Ireland Land and Property" (wikitext supplied by James, 2026-10-07)

## Amendment log

### A1. Current text relocated to the architecture chapters

- **Date:** 2026-10-09
- **Source:** 0050 §14
- **Change:** relocates §1–§8

### A2. A parser's `split` takes a list of separators

- **Date:** 2026-12-16
- **Source:** Direct: Claude, while building the FamilySearch demo's extractor prototype (SCA-639), 2026-12-16; confirmed by James, 2026-12-16
- **Change:** extends §3
- **Summary:** A parser's `split` may be a list of separators as well as one, and the value is split on each in turn. The FamilySearch tables name several record types or languages in one cell with both commas and "and" ("Baptisms, confirmations, marriages, and deaths", "Danish and Greenlandic"), which one separator could not split: with `","` alone, 111 rows of the Greenland page read "Danish and Greenlandic" as one string no value map could hold. A regular expression would have done the same, but a list keeps the setting as plain as the single separator it extends. Text in 13 §7.3.

### A3. Mappings are recursive, and unmapped strings get suggestions

- **Date:** 2026-12-29
- **Source:** Direct: James, design discussion of 2026-12-29; the form of `max_call_depth` and of `subject = none`, Claude, while recording it, 2026-12-29; confirmed by James, 2026-12-29
- **Change:** amends §1; extends §2, §3, §4, §6
- **Summary:** A parser that meets a template call in a value reads it through that template's own mapping, to a configured limit of calls, 6 by default; James asked whether mappings could be recursive and set the limit. A call mapped as a subject gives its item, and a new `subject = none` with a `value` gives a plain value, such as a date. Reading stays on the parse tree and expands nothing, so what a template computes is out of reach, and a call no mapping reads is reported. The limit is the source's `max_call_depth`, the outermost call counted. Unmapped strings come with Wikidata items found by label in the source's language, for a person to accept; the rule that strings are collected and not guessed stands. Positional parameters are named by number only: a TemplateData name can be changed on the source wiki, so the drafting command writes it as a comment. Settles Q1 and Q3, and withdraws Q2 (SCA-565). Chapter text: 13 §6.2, §7.1, §7.2, §7.3, §7.4, §7.5.

Replaced text: 13 §7.1.
