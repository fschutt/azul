#!/usr/bin/env python3
"""Fast checks for the bug CLASSES that shipped a broken 0.2.0 release.

Every one of these failures had the same shape: a name or a capability is
produced in one place and consumed in another, and nothing asserts the two
agree. None is visible to a compiler, and each cost a full CI run — or a whole
release — to discover:

  * `azul-writer` built a binary called `azwriter`; CI staged
    `target/release/<package>`, missed, and a `[reuse]` branch reported success.
    Three desktop downloads 404'd for an entire version.
  * api.json bound `MapWidget.dom` to azul-layout's PLACEHOLDER, so the map
    panned and never painted a tile on every desktop platform, while
    `map_widget_dom` — which wires the tile worker — had zero callers.
    `VideoWidget.dom` had the identical bug.
  * deploy_pages checks out with cone-mode off; a script it runs by path was
    not in the sparse list, so the deploy died on a missing file. The same trap
    silently disabled the registry mirrors for two months in 2026.

This runs in the preflight tier: checkout + python, no compilation, ~1 second.
The equivalent Rust tests (dll/tests/*_contract.rs) still exist and are more
precise; this exists so a doomed run dies in the first two minutes instead of
after an hour of building artifacts nobody can publish.

Exit 0 = all contracts hold. Exit 1 = at least one is broken, with the reason.
"""

import fnmatch
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FAILURES: list[str] = []


def fail(check: str, msg: str) -> None:
    FAILURES.append(f"[{check}] {msg}")


# --------------------------------------------------------------------------
# 1. Demo naming: package == [[bin]] name == release asset stem, all AzXxx.
#
# WHICH apps: every [[app]] of scripts/demo_apps.toml, the ONE list of the demo apps (rust.yml builds
# from it, the release page is generated from it). This keeps no list of its own and does not read the
# workflow: `scripts/demo_apps.py check` is what holds rust.yml to the manifest.
#
# This job runs on the runner's own python3 (3.10 on ubuntu-22.04: no tomllib), so the manifest is read
# line by line like the Cargo.toml files below; scripts/test_preflight_contracts.py holds that reader to
# tomllib on the real manifest.
# --------------------------------------------------------------------------
DEMO_MANIFEST = "scripts/demo_apps.toml"
STRING_KEY = re.compile(r'^(?P<key>[A-Za-z0-9_-]+)\s*=\s*"(?P<value>[^"]*)"')


def parse_demo_manifest(text: str) -> list[dict]:
    """[{"package", "dir", "pending"}] of every [[app]] of a scripts/demo_apps.toml text, in order.

    `package` and `dir` are the string keys of the [[app]] table itself; `pending` is true when the app
    has a `known_failing` table (or key): its build is listed as a known failure, with the reason, and the
    app is not held to a binary it does not have yet. Sub-tables ([app.android], [app.ios.usage]) belong
    to the app above them, any other table ends it."""
    apps: list[dict] = []
    in_app_table = False
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            header = line.split("#", 1)[0].strip()
            in_app_table = header == "[[app]]"
            if in_app_table:
                apps.append({"package": None, "dir": None, "pending": False})
            elif header == "[app.known_failing]" and apps:
                apps[-1]["pending"] = True
            continue
        if not in_app_table:
            continue
        m = STRING_KEY.match(line)
        if m and m.group("key") in ("package", "dir", "cargo_package"):
            apps[-1][m.group("key")] = m.group("value")
        elif line.startswith("known_failing"):
            apps[-1]["pending"] = True  # the inline form: known_failing = { android = "why" }
    return apps


def cargo_names(text: str) -> tuple:
    """(the [package] name, the name of every [[bin]]) of a Cargo.toml text."""
    package = None
    bins: list[str] = []
    table = ""
    for raw in text.splitlines():
        line = raw.strip()
        if line.startswith("["):
            table = line.split("#", 1)[0].strip()
            continue
        m = STRING_KEY.match(line)
        if not m or m.group("key") != "name":
            continue
        if table == "[package]" and package is None:
            package = m.group("value")
        elif table == "[[bin]]":
            bins.append(m.group("value"))
    return package, bins


def check_demo_naming() -> None:
    manifest = ROOT / DEMO_MANIFEST
    if not manifest.is_file():
        fail("demo-naming", f"{DEMO_MANIFEST} is missing: it is the one list of the demo apps")
        return
    text = manifest.read_text(encoding="utf-8")
    apps = parse_demo_manifest(text)
    tables = sum(1 for line in text.splitlines() if line.strip() == "[[app]]")
    if not apps or len(apps) != tables:
        fail("demo-naming", f"{DEMO_MANIFEST}: read {len(apps)} apps for {tables} [[app]] tables")
        return
    seen: set[str] = set()
    for app in apps:
        pkg, d = app["package"], app["dir"]
        if not pkg or not d:
            fail("demo-naming", f"{DEMO_MANIFEST}: an [[app]] without a package or a dir: {app}")
            continue
        if pkg in seen:
            fail("demo-naming", f"{pkg} is listed twice in {DEMO_MANIFEST}")
        seen.add(pkg)
        if not (pkg.startswith("Az") and len(pkg) > 2 and pkg[2].isupper() and pkg.isalnum()):
            fail("demo-naming", f"package '{pkg}' breaks the AzXxx convention")
        cargo = ROOT / d / "Cargo.toml"
        if not cargo.is_file():
            fail("demo-naming", f"{pkg}: {d}/Cargo.toml is missing")
            continue
        package, bins = cargo_names(cargo.read_text(encoding="utf-8"))
        if package != app.get("cargo_package", pkg):
            fail(
                "demo-naming",
                f"{d} declares package '{package or '?'}', {DEMO_MANIFEST} says '{app.get('cargo_package', pkg)}'",
            )
        # the staged binary must be the one the page links: one [[bin]] is named after the package
        # (an app whose build is a known failure says why in the manifest and is not held to it)
        if bins and pkg not in bins and not app["pending"]:
            fail(
                "demo-naming",
                f"{pkg} builds no binary named '{pkg}' (its [[bin]] are {bins}). CI stages the "
                f"binary cargo reports, but the release page links '<package>-<os>' - "
                f"a mismatch is a 404 that no job reports as an error.",
            )


# --------------------------------------------------------------------------
# 2. Widget wiring: a *_widget_dom in azul-dll must be reachable from api.json.
# --------------------------------------------------------------------------
def check_widget_wiring() -> None:
    api = (ROOT / "api.json").read_text()
    glue = list((ROOT / "dll/src/unified").rglob("*.rs")) + list(
        (ROOT / "dll/src/desktop/extra").rglob("*.rs")
    )
    for f in glue:
        for line in f.read_text(errors="ignore").splitlines():
            t = line.strip()
            if not t.startswith("pub fn "):
                continue
            name = re.match(r"pub fn ([A-Za-z0-9_]+)", t)
            if not name:
                continue
            name = name.group(1)
            if not name.endswith("_widget_dom"):
                continue
            if name not in api:
                fail(
                    "widget-wiring",
                    f"{name} exists to wire a background worker, and api.json never "
                    f"routes a widget's dom() through it. The widget ships bound to "
                    f"azul-layout's placeholder: it renders, then never receives data, "
                    f"silently, on every platform.",
                )

    # And the reverse: the two known widgets must not be bound to the placeholder.
    for widget, fn in (("MapWidget", "map_widget_dom"), ("VideoWidget", "video_widget_dom")):
        at = api.find(f'"{widget}"')
        if at == -1:
            continue
        blk = api[at : at + 20000]
        dom_at = blk.find('"dom": {')
        if dom_at == -1:
            continue
        body_at = blk.find('"fn_body"', dom_at)
        if body_at == -1:
            continue
        body = blk[body_at : body_at + 200]
        if fn not in body:
            fail(
                "widget-wiring",
                f"{widget}.dom is not routed through {fn} — that is the placeholder "
                f"binding that made the map pan without ever painting a tile.",
            )


# --------------------------------------------------------------------------
# 3. deploy_pages runs scripts by path; sparse checkout must include them.
# --------------------------------------------------------------------------
def check_sparse_checkout() -> None:
    wf = (ROOT / ".github/workflows/rust.yml").read_text()
    start = wf.find("\n  deploy_pages:")
    if start == -1:
        fail("sparse-checkout", "no deploy_pages job found")
        return
    body = wf[start + 1 :]
    nxt = re.search(r"\n  (?!-)(?!#)[A-Za-z0-9_]+:\n", body)
    region = body[: nxt.start()] if nxt else body

    # the block of deploy_pages itself: another job (release_gate) has one of its own
    at = region.find("sparse-checkout: |")
    if at == -1:
        fail("sparse-checkout", "deploy_pages declares no sparse-checkout block")
        return
    end = region.find("sparse-checkout-cone-mode:", at)
    listed = {
        l.strip()
        for l in region[at:end].splitlines()[1:]
        if l.strip() and not l.strip().startswith("#")
    }

    invoked = set()
    for line in region.splitlines():
        t = line.strip()
        if t.startswith("#"):
            continue
        for pat in ("python3 scripts/", "bash scripts/", "sh scripts/", "./scripts/"):
            i = t.find(pat)
            if i != -1:
                name = re.match(r"[A-Za-z0-9_.\-]+", t[i + len(pat) :])
                if name:
                    invoked.add("scripts/" + name.group(0))

    if not invoked:
        fail("sparse-checkout", "found no scripts invoked in deploy_pages — matcher broken")
        return
    for s in sorted(invoked - listed):
        fail(
            "sparse-checkout",
            f"deploy_pages runs {s} by path but does not check it out. cone-mode is "
            f"off, so the file is simply ABSENT: the step dies with 'No such file or "
            f"directory', or — if guarded by || true — passes while doing nothing, "
            f"which is how the registry mirrors were dead for two months behind a "
            f"green deploy.",
        )


# --------------------------------------------------------------------------
# 4. api.json must stay parseable — a broken fn_body ships in 30+ bindings.

# --------------------------------------------------------------------------
def _strip_rust_comments(src: str) -> str:
    """Drop // and /* */ so a check never matches prose about the bug it hunts."""
    src = re.sub(r"/\*.*?\*/", "", src, flags=re.S)
    return re.sub(r"//[^\n]*", "", src)


# Widget files whose runtime display/opacity override is NOT yet known to be
# cleared. This list is DEBT, not a blessing: the check exists to stop the shape
# from spreading, and every entry is a candidate instance of the bug below.
# Shrink it, never grow it.
OVERRIDE_LATCH_DEBT = {
    "alert.rs",
    "check_box.rs",
    "chip.rs",
    "modal.rs",
    "popover.rs",
    "radio_group.rs",
    "toast.rs",
    "tooltip.rs",
}


def check_widget_override_latch() -> None:
    """A widget that overrides display/opacity must be able to UNDO it.

    `info.set_css_property` records a USER OVERRIDE. `migrate_user_overrides_from`
    copies overrides onto every rebuild and they OUTRANK the cascade — forever.
    So a widget that hides something imperatively, while its own `dom()` also
    derives that property from state, permanently wins over `dom()`:

      * the Accordion latched a clicked-open section open for the life of the
        window, ignoring the state flag entirely;
      * `set_placeholder_visible` hid a TextInput's placeholder on the first
        keystroke and it never came back, even over an emptied field.

    Both were the same defect, found weeks apart, and the second was found only
    because a user reported a blank field. The remedy in both cases was
    `CssProperty::initial(...)` — clear the override when the callback asks for a
    rebuild (the fresh cascade is authoritative), keep the concrete value when it
    does not (there is no rebuild coming, so the override IS the mechanism).

    Checked syntactically: a file that overrides display/opacity must contain at
    least one `CssProperty::initial(`. That does not prove the clear is on the
    right path — only a test can — but it does prove the author knew the
    override has to be undone.
    """
    wdir = ROOT / "layout" / "src" / "widgets"
    if not wdir.is_dir():
        fail("override-latch", f"missing widget directory {wdir}")
        return
    for f in sorted(wdir.glob("*.rs")):
        src = _strip_rust_comments(f.read_text(encoding="utf-8", errors="replace"))
        # `set_css_property(node, CssProperty::const_display(..))`, possibly wrapped.
        overrides = re.findall(
            r"set_css_property\s*\([^;]{0,200}?(const_display|const_opacity|Display\s*\(|Opacity\s*\()",
            src,
            flags=re.S,
        )
        if not overrides:
            continue
        if "CssProperty::initial(" in src:
            if f.name in OVERRIDE_LATCH_DEBT:
                fail(
                    "override-latch",
                    f"{f.name} now clears its overrides — remove it from "
                    f"OVERRIDE_LATCH_DEBT so the check keeps holding it to that.",
                )
            continue
        if f.name in OVERRIDE_LATCH_DEBT:
            continue
        fail(
            "override-latch",
            f"{f.name} overrides display/opacity via set_css_property but never "
            f"calls CssProperty::initial(...) to clear it. A user override "
            f"outranks the cascade on EVERY later rebuild, so whatever dom() "
            f"derives for that property is dead from here on (the Accordion "
            f"latch, and the TextInput placeholder that never came back). "
            f"Clear it when the callback returns RefreshDom; keep the concrete "
            f"value when it does not.",
        )


# Widgets in the reference demo that own USER-EDITABLE state. Each must have its
# value fed back into `Showcase`, or an unrelated `RefreshDom` silently discards
# whatever the user did.
DEMO_STATEFUL_WIDGETS = (
    "TextInput",
    "NumberInput",
    "TextArea",
    "ColorInput",
    "Slider",
    "Switch",
    "CheckBox",
    "RadioGroup",
    "Segmented",
    "DropDown",
    "DatePicker",
    "TimePicker",
    "Stepper",
    "Pagination",
)


def _demo_sources(check: str) -> list:
    """Every source file of the AzWidgets demo as (name, comment-free text).

    The demo is split into modules (lib.rs, forms.rs, video.rs, ...); a check
    that read only lib.rs never saw a widget built in the others.
    """
    src_dir = ROOT / "examples" / "azul-widgets" / "src"
    if not (src_dir / "lib.rs").is_file():
        fail(check, f"missing demo source {src_dir / 'lib.rs'}")
        return []
    return [
        (f.name, _strip_rust_comments(f.read_text(encoding="utf-8", errors="replace")))
        for f in sorted(src_dir.glob("*.rs"))
    ]


def check_demo_state_round_trip() -> None:
    """Every stateful widget in the demo must round-trip its value to the host.

    Widgets are rebuilt from host state on EVERY layout. A widget constructed
    from a literal with no `on_*` hook therefore snaps back to that literal the
    moment anything returns `RefreshDom` — and since almost every callback in
    the demo bumps a counter and returns one, "anything" means "another widget".

    This shape has now been found six times: DropDown had no setter at all, the
    DatePicker/TimePicker/ComboBox looked completely dead, the NumberInput
    merged typed text into a stale value ("3342"), and the TextInput silently
    lost everything typed into it while its placeholder stayed hidden. The demo
    is the reference every app is copied from, so it is the right place to pin
    the contract.
    """
    sources = _demo_sources("demo-round-trip")
    for fname, src in sources:
        for m in re.finditer(r"\b([A-Z][A-Za-z]*)::create\s*\(", src):
            name = m.group(1)
            if name not in DEMO_STATEFUL_WIDGETS:
                continue
            tail = src[m.end(): m.end() + 900]
            stop = tail.find(".dom()")
            span = tail if stop == -1 else tail[:stop]
            if not re.search(r"\.with_on_\w+", span):
                line = src[: m.start()].count("\n") + 1
                fail(
                    "demo-round-trip",
                    f"{name}::create(...) near line {line} of the AzWidgets demo's {fname} has "
                    f"no .with_on_* hook, so its value is never stored in Showcase. "
                    f"The widget is rebuilt from host state every layout, so the "
                    f"next RefreshDom from ANY other callback throws away whatever "
                    f"the user typed or picked.",
                )


# Widgets in the reference demo that have no text of their own to derive an
# accessible name from: only the call site knows what each one is called. The
# widget warns at build time (`warn_widget_needs_a_name`), and a ProgressBar's
# role node is rendered inside its VirtualView, where a name patched onto the
# finished Dom never arrives - so the name goes on the BUILDER.
DEMO_NAMED_WIDGETS = ("Slider", "Switch", "CheckBox", "RadioGroup", "ProgressBar")


def check_demo_accessibility() -> None:
    """The reference demo builds what it teaches, or its launch log says otherwise.

    The runtime lints print on every launch of an unnamed control
    (`[a11y-widget] Slider was built without an accessible name`) and of a
    `<div>` whose only child is text (`[div-as-text]`: a label belongs in a
    span, prose in a p, a section title in a heading). The demo is the page
    every app is copied from, so it must be silent.
    """
    src_dir = ROOT / "examples" / "azul-widgets" / "src"
    for fname, src in _demo_sources("demo-a11y"):
        for m in re.finditer(r"\b([A-Z][A-Za-z]*)::create\s*\(", src):
            name = m.group(1)
            if name not in DEMO_NAMED_WIDGETS:
                continue
            tail = src[m.end(): m.end() + 900]
            stop = tail.find(".dom()")
            span = tail if stop == -1 else tail[:stop]
            if ".with_accessibility_name(" not in span:
                line = src[: m.start()].count("\n") + 1
                fail(
                    "demo-a11y",
                    f"{name}::create(...) near line {line} of the AzWidgets demo's {fname} has "
                    f"no .with_accessibility_name(..) before .dom(). It has no text "
                    f"to derive a name from, so a screen reader announces only its "
                    f"role, and the widget warns about it on every launch.",
                )
    for f in sorted(src_dir.glob("*.rs")):
        text = _strip_rust_comments(f.read_text(encoding="utf-8", errors="replace"))
        for m in re.finditer(r"\bcreate_div_with_text\s*\(", text):
            line = text[: m.start()].count("\n") + 1
            fail(
                "demo-a11y",
                f"examples/azul-widgets/src/{f.name} near line {line} builds a "
                f"<div> whose only child is text: use create_span_with_text for a "
                f"label, create_p_with_text for prose, or a heading for a title "
                f"(the runtime div-as-text lint reports it on every launch).",
            )


# --------------------------------------------------------------------------
def check_api_json_parses() -> None:
    try:
        json.load(open(ROOT / "api.json"))
    except Exception as e:  # noqa: BLE001 - report any parse failure verbatim
        fail("api-json", f"api.json does not parse: {e}")


# --------------------------------------------------------------------------
# 7. No CI job both runs Miri and can leak secrets into a cache.
#
# Miri stores the environment it was invoked with under target/ so it can
# reuse it between the several rustc invocations one `cargo miri` makes
# (rust-lang security advisory, 2026-09-21). A job that runs Miri, holds a
# secret in its environment, and saves target/ to a cache therefore writes
# that secret into an artifact that pull requests can read - including pull
# requests opened by anyone who has landed a change before.
#
# Our Miri jobs have neither secrets nor a target/miri cache, so nothing
# leaked. This keeps it that way: the advisory's own advice is to make sure
# the combination cannot arise, because it is not Miri-specific - any tool
# may put its environment in a build directory, and build scripts certainly
# can.
# --------------------------------------------------------------------------
WORKFLOW_DIR = ROOT / ".github" / "workflows"

# `  job-name:` at the one indentation level `jobs:` uses.
JOB_HEADER = re.compile(r"^  ([A-Za-z0-9_-]+):\s*$")

# An actual INVOCATION, not the word. A job named `miri`, a `needs:` entry
# naming it, and a comment explaining any of this are all just text.
RUNS_MIRI = re.compile(r"cargo\s+(?:\+\S+\s+)?miri\b|--component\s+miri\b")


def _jobs(text: str) -> list[tuple[str, int, str]]:
    """(name, first line number, body) per job, by indentation."""
    lines = text.split("\n")
    starts = [(i, m.group(1)) for i, l in enumerate(lines) if (m := JOB_HEADER.match(l))]
    out = []
    for (i, name), (j, _) in zip(starts, starts[1:] + [(len(lines), "")]):
        body = lines[i:j]
        # A comment block ABOVE a job header documents that job, not the one
        # before it - and a comment about Miri is not a job running Miri.
        while body and (not body[-1].strip() or body[-1].lstrip().startswith("#")):
            body.pop()
        out.append((name, i + 1, "\n".join(body)))
    return out


def check_miri_cache_secrets() -> None:
    for wf in sorted(WORKFLOW_DIR.glob("*.yml")):
        for name, line, body in _jobs(wf.read_text()):
            if not RUNS_MIRI.search(body):
                continue
            where = f"{wf.relative_to(ROOT)}:{line} job `{name}`"
            if "secrets." in body:
                fail(
                    "miri-cache",
                    f"{where} runs Miri AND references a secret. Miri writes its "
                    f"environment into target/, so the secret can reach a cached "
                    f"build directory. Move the secret to a job that does not run "
                    f"Miri.",
                )
            if "actions/cache@" in body or "rust-cache" in body:
                fail(
                    "miri-cache",
                    f"{where} runs Miri AND saves a cache. Even with no secret "
                    f"today, this is half of the leak: anything later added to the "
                    f"job's environment would be written to target/ and published "
                    f"to a cache pull requests can read. Keep Miri in a job that "
                    f"caches nothing.",
                )


# --------------------------------------------------------------------------
# 8. Naming: "theme" is the app theme, "mode" is light / dark / system.
#
# User ruling 2026-09-29. Before it, the same call meant both:
# `LayoutCallbackInfo::get_theme` returned light / dark while
# `CallbackInfo::get_theme` returned the app theme, and the light / dark API
# was `*_color_scheme`. Every binding generates its method names from these,
# so a new `*_color_scheme` fn is a third name for the mode in 30+ languages.
# The OS's own `color-scheme` setting (the XDG portal key) is read by private
# fns and stays as it is; only PUBLIC fns are held to the ruling.
# --------------------------------------------------------------------------
PUB_COLOR_SCHEME_FN = re.compile(
    r"\bpub(?:\s*\([^)]*\))?\s+(?:const\s+)?(?:unsafe\s+)?(?:extern\s+\"[^\"]*\"\s+)?"
    r"fn\s+([A-Za-z0-9_]*color_scheme[A-Za-z0-9_]*)"
)


def check_mode_naming() -> None:
    for crate in ("core", "layout", "dll"):
        src_dir = ROOT / crate / "src"
        if not src_dir.is_dir():
            fail("mode-naming", f"missing source directory {src_dir}")
            continue
        for f in sorted(src_dir.rglob("*.rs")):
            src = _strip_rust_comments(f.read_text(encoding="utf-8", errors="replace"))
            for m in PUB_COLOR_SCHEME_FN.finditer(src):
                line = src[: m.start()].count("\n") + 1
                fail(
                    "mode-naming",
                    f"{f.relative_to(ROOT)} near line {line}: pub fn {m.group(1)}. Light / dark "
                    f"/ system is the MODE (`get_mode`, `set_mode`, `AppConfig::with_mode`) and "
                    f"the app theme is the THEME; a `color_scheme` name is a third spelling "
                    f"of the mode that every binding would generate.",
                )


# --------------------------------------------------------------------------
# 10. A download URL names the place the file is.
#
# The trim step of rust.yml moves some files of release/<version>/ from Pages to the GitHub Release
# (the LARGE collector), and deploy.rs links them through asset_url(). The install steps of api.json
# and the guides write their URLs by hand. A step that still names Pages for a moved file is a 404
# the day the site goes live, and the post-release checks find it after a three hour run.
#
# So: a Pages URL (`/ui/release/<version>/<file>`) in api.json or in a guide must not name a file the
# collector moves, and a Release URL must name one the collector moves.
# --------------------------------------------------------------------------
RELEASE_DOWNLOAD = re.compile(
    r"https://github\.com/fschutt/azul/releases/download/(?:\$VERSION|%VERSION%|[0-9][0-9.]*)/([A-Za-z0-9_.\-$%]+)"
)
PAGES_RELEASE = re.compile(
    r"(?:\$HOSTNAME|%HOSTNAME%|https://azul\.rs)/ui/release/(?:\$VERSION|%VERSION%|[0-9][0-9.]*)/([A-Za-z0-9_.\-/$%]+)"
)


def collector_patterns(workflow: str) -> tuple[list[str], list[str]]:
    """(names the collector moves, names it keeps) from the `find` of the LARGE collector in rust.yml."""
    start = workflow.index("LARGE=()")
    end = workflow.index("UPLOADED_NAMES=()", start)
    moves, keeps = [], []
    for m in re.finditer(r"(!\s*)?-name '([^']+)'", workflow[start:end]):
        (keeps if m.group(1) else moves).append(m.group(2))
    return moves, keeps


def collector_moves(name: str, moves: list[str], keeps: list[str]) -> bool:
    return any(fnmatch.fnmatchcase(name, p) for p in moves) and not any(
        fnmatch.fnmatchcase(name, p) for p in keeps
    )


def file_name(raw: str) -> str:
    """The file a URL names, with the version marker of the docs filled in."""
    return raw.replace("$VERSION", "0.2.0").replace("%VERSION%", "0.2.0")


def release_url_problems(text: str, where: str, moves: list[str], keeps: list[str]) -> list[str]:
    problems = []
    for m in PAGES_RELEASE.finditer(text):
        name = file_name(m.group(1))
        if "/" not in name and collector_moves(name, moves, keeps):
            problems.append(
                f"{where}: {m.group(0)} names Pages, but the trim step moves {name} to the GitHub Release"
            )
    for m in RELEASE_DOWNLOAD.finditer(text):
        name = file_name(m.group(1))
        # `libazul-<label>.a.tar.gz`, the mobile libraries and the demos are uploaded by their own steps.
        if name.startswith(("libazul-", "Az")):
            continue
        if not collector_moves(name, moves, keeps):
            problems.append(
                f"{where}: {m.group(0)} names the GitHub Release, but the trim step leaves {name} on Pages"
            )
    return problems


def check_release_urls() -> None:
    workflow = (ROOT / ".github/workflows/rust.yml").read_text(encoding="utf-8")
    moves, keeps = collector_patterns(workflow)
    if len(moves) < 30:
        fail("release-urls", f"the LARGE collector of rust.yml lists only {len(moves)} patterns: was it renamed?")
        return
    sources = [ROOT / "api.json", *sorted((ROOT / "doc/guide").rglob("*.md"))]
    for f in sources:
        for problem in release_url_problems(f.read_text(encoding="utf-8"), str(f.relative_to(ROOT)), moves, keeps):
            fail("release-urls", problem)


def main() -> int:
    check_api_json_parses()
    check_demo_naming()
    check_widget_wiring()
    check_widget_override_latch()
    check_demo_state_round_trip()
    check_demo_accessibility()
    check_sparse_checkout()
    check_miri_cache_secrets()
    check_mode_naming()
    check_release_urls()

    if FAILURES:
        print("preflight contracts FAILED:\n", file=sys.stderr)
        for f in FAILURES:
            print(f"  {f}\n", file=sys.stderr)
        return 1
    print(
        "preflight contracts OK (naming, widget wiring, override latch, "
        "demo round-trip, demo a11y, sparse checkout, api.json, miri/cache/secrets, "
        "mode naming, release URLs)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
