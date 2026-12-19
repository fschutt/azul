---
slug: events/formatting
title: Locale Formatting
language: en
canonical_slug: events/formatting
audience: external
maturity: wip
guide_order: 70
topic_only: false
short_desc: Locale-aware numbers, dates, lists, plurals and collation from inside a callback
prerequisites: [hello-world, events, events/callbacks]
tracked_files:
  - layout/src/callbacks.rs
  - core/src/icu.rs
default-search-keys:
  - CallbackInfo
  - IcuResult
  - PluralCategory
  - FormatLength
  - format_integer
  - format_date
  - pluralize
  - sort_strings
---

# Locale Formatting

`CallbackInfo` exposes ICU-backed formatting, pluralization, and collation for numbers, dates, lists, and strings.

## Introduction

Each formatting method takes an explicit BCP-47 locale tag (such as `"en-US"` or `"de-AT"`), allowing different locales in the same window.

Date and time methods return `IcuResult`; number, plural, and list formatting methods return `String`.

## Numbers

```rust,ignore
let n = info.format_integer("de-DE".into(), 1_234_567);      // "1.234.567"
let x = info.format_decimal("de-DE".into(), 1234, 2);        // "12,34"
```

`format_decimal()` takes an integer value and decimal-place scale (`i16`) to avoid IEEE-754 rounding error.

## Dates and times

```rust,ignore
let d = info.format_date("fr-FR".into(), date, FormatLength::Long);
let t = info.format_time("fr-FR".into(), time, /* include_seconds */ false);
let dt = info.format_datetime("fr-FR".into(), datetime, FormatLength::Short);
```

`FormatLength` (`Short`, `Medium`, `Long`) selects locale-specific field order and verbosity.

`get_current_time()` returns an `Instant` from the framework's clock (consistent with timers and animations).

## Plurals

Provide all six CLDR categories (`zero`, `one`, `two`, `few`, `many`, `other`) and `pluralize` selects the matching form for `locale`:

```rust,ignore
let s = info.pluralize(
    locale, count,
    "no files".into(), "one file".into(), "two files".into(),
    "{} files".into(), "{} files".into(), "{} files".into(),
);
```

`get_plural_category(locale, value)` returns the `PluralCategory` directly.

## Lists

```rust,ignore
let s = info.format_list(locale, items, ListType::And);
```

`ListType` (`And`, `Or`, `Unit`) applies locale conjunctions and punctuation.

## Sorting and comparing

Locale collation orders characters (such as `ä` in German vs Swedish) and normalizes Unicode equivalence:

```rust,ignore
let sorted = info.sort_strings(locale, names);
let ord = info.compare_strings(locale, a, b);   // -1, 0, 1
let same = info.strings_equal(locale, a, b);
```

`strings_equal()` performs locale-aware collation equality rather than raw byte comparison.

## More methods

**Numbers** - `format_integer`, `format_decimal`.

**Dates and times** - `format_date`, `format_time`, `format_datetime`, `get_current_time`.

**Plurals and lists** - `pluralize`, `get_plural_category`, `format_list`.

**Collation** - `sort_strings`, `compare_strings`, `strings_equal`.

**Other** - `get_icu_localizer` returns an `IcuLocalizerHandle`; `get_string_contents(node_id)` reads a text node's localized string.
