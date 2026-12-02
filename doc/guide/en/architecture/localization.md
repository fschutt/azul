---
slug: architecture/localization
title: Localization
language: en
canonical_slug: architecture/localization
audience: external
maturity: mature
guide_order: 43
topic_only: false
short_desc: Translating your application into multiple languages using Fluent
prerequisites: [dom, architecture]
default-search-keys:
  - Fluent
  - Localization
  - Localizer
  - Translation
  - AzString
---

# Localization

Azul has native integration with Mozilla's [Fluent](https://projectfluent.org/) localization. 
Azul traverses the DOM and applies translations automatically based on the active locale 
before the UI is laid out and rendered. 

When your translation string requires parameters (like `"Welcome back, { $userName }"`), 
you can attached the argument values in the DOM, so that they are localized according to 
the correct pluralization rules (one `apple`, many `apples`).

## Translatable Strings

To mark strings as translatable, you need to use the `String::tr` function, which sets a
special "flag" marker on the string internally to mark it as a "translation" string instead
of a regular one.

Additionally, the `Dom` node has `set_fluent_args` and `with_fluent_args` to attach `I32`, 
`F32` or `String` arguments to your localization, i.e.:

```rust
let text = Dom::create_p_with_text(String::tr("welcome-message"))
.with_fluent_args(vec![
    FluentArgKV {
        key: "userName".into(),
        value: FluentArg::String("Alice".into()),
    }
]);
```

## Startup

Assuming you have `.ftl` files like this:

```fluent
# resources/en.ftl
welcome-message = Welcome back, { $userName }!
button-save = Save Changes
```

```fluent
# resources/de.ftl
welcome-message = Willkommen zurück, { $userName }!
button-save = Änderungen speichern
```

You then add these resources to your `AppConfig` before creating the app:

```rust
let mut app_config = AppConfig::default();

let mut locales = StringPairVec::new();
locales.push(StringPair::new(
    "en".into(),
    include_str!("resources/en.ftl").into()
));
locales.push(StringPair::new(
    "de".into(),
    include_str!("resources/de.ftl").into()
));

app_config.fluent_locales = locales;
```

### Localizing XML

If you are using XML parsing, you can mark strings for translation using the `data-l10n` attribute. 
Any node with `data-l10n` will have its text content resolved as a localization key. You can also 
pass formatting arguments directly via `data-l10n-<arg>` attributes:

```xml
<!-- This will lookup "welcome-message" and pass "Alice" as the userName argument -->
<!-- Result: <p>Welcome back, Alice!</p> -->
<p data-l10n="welcome-message" data-l10n-userName="Alice"></p>
```

## Fallback Languages

The localization system supports fallback chains. If a translation 
key is missing in the current locale (e.g. `fr-CA`), Azul will automatically 
search the fallback locale (e.g. `fr`), and finally the global default 
fallback behavior (which can be configured to either render the raw translation 
key, or an empty string) if the key is missing entirely.

## Changing Locale

You can change the active locale dynamically during runtime via `CallbackInfo::set_locale` in any 
event callback. Under normal circumstances this does not cause a full refresh, only the strings are
re-localized. However, the `LayoutCallbackInfo::is_rtl` functions can be used to mark a dependence
of the `Dom` structure on the RTL-ness, for example to adjust for different layouts.

```rust
fn on_click(data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_locale("de".into()); // triggers re-localization, but not relayout
    Update::DoNothing // set to RefreshDom to force re-layout
}
```

The locale is the app's choice, not one window's: a window opened afterwards (a dialog) starts
in it. An empty locale (`info.set_locale("".into())`) follows the system's language again - the
"System" entry of a Language setting.

## The System's Language Changes

The window's language is the system's unless the app chose one. A change of the system's language
under a running app (the person changes the phone's language, or says it in a scenario with the
`set_system_language` step) is a change of the window's system style, and it reaches the app
without a restart: the DOM's `String::tr` text is translated again in place, `layout()` runs again
where it read the locale (`LayoutCallbackInfo::get_locale` or `is_rtl`, and the text it builds
for it, as `t()` of an app's helpers does) and a window listener hears
`WindowEventFilter::SystemStyleChanged`. The language the app chose with `set_locale` stays while
it stands. Where the platform tells a running app about a language change is in
[The language](../system/accessibility.md#the-language) of the accessibility guide.

## Text That Is No DOM

The layout pass translates the DOM's `String::tr` text. A notification's title and body, a native
dialog's words and other text that never becomes a DOM text node are translated in a callback with
`CallbackInfo::translate`, in the window's active locale:

```rust
let body = info.translate("backup-done".into(), vec![FluentArgKV {
    key: "count".into(),
    value: FluentArg::I32(12),
}].into());
```

## The Engine's Own Words

A widget of the engine (the window controls of a title bar, a sidebar's handle) has words of its own that no app wrote: the
names it tells a screen reader. It cannot ask an app for them, because an app may register no resources at all, so the widget
declares a key (`String::tr("azul-csd-close")` as an accessible name, a description, a tooltip title, or as a text node) and the
window says it with the engine's table of words, English and German (`layout/src/engine_words.rs`, one row per key named
`azul-<widget>-<what>`): the accessibility tree, the layout pass's translation of text nodes (also for an app that registered no
resources) and `CallbackInfo::translate` all read through it. An app that wants other words, or another language, defines the
same id in its own resources: its message wins. A key nobody has a word for is said as it is.

## Translation Completeness

In large applications, it is easy to forget to translate a string. Azul provides a 
built-in checking utility to ensure all keys used in your code have translations 
in all loaded locales.

You can request a `TranslationCompletenessReport` from the `AppConfig` after 
initialization, or check it during your test suite.

```rust
let report = app_config.check_translations();
if !report.missing_keys.is_empty() {
    println!("Warning: Missing translations for keys: {:?}", report.missing_keys);
}
```

You can then create a test to assert the complete translation of all strings
in your CI pipeline.
