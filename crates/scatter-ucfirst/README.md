# scatter-ucfirst

Upper-case the first letter of a wiki title or a user name the way MediaWiki does.

MediaWiki normalizes a page title and a user name by upper-casing the first letter
(`Language::ucfirst`). For a letter outside ASCII it takes the letter's **title case**, which is
not always its upper case, and never more than that one letter's mapping. Rust's
`char::to_uppercase` gives the upper case, so the two differ for 136 letters:

| Written | MediaWiki | `to_uppercase` |
|---|---|---|
| `ßtraße` | `Sstraße` | `SStraße` |
| `ǆemal` | `ǅemal` | `Ǆemal` |
| `ﬁsh` | `Fish` | `FIsh` |
| `აბგ` (Georgian) | `აბგ` | `Აბგ` |

This crate is that one function, with no dependencies and no I/O. It builds for
`wasm32-unknown-unknown`.

```rust
use scatter_ucfirst::ucfirst;

assert_eq!(ucfirst("main page"), "Main page");
assert_eq!(ucfirst("ßtraße"), "Sstraße");
```

## What it does not do

- It does not read `$wgOverrideUcfirstCharacters`, by which a wiki keeps an older PHP's casing
  for chosen letters (the Wikimedia wikis set it). It is MediaWiki 1.43 on PHP 8 with no override.
- It does nothing else of a title's normalization: underscores, whitespace and namespaces are
  the caller's.

Its test holds it to what PHP 8's `mb_convert_case( $letter, MB_CASE_TITLE )` makes of every
letter whose title case is not its upper case.

It is part of [Triplespace](https://triplespace.readthedocs.io/) and knows nothing about it. The
code comments cite Triplespace's decision records and architecture chapters (`0129 §2`,
`22 §1.2`), which are published there.

Licence: GPL-3.0-or-later.
