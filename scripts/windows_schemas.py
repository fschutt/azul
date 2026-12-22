#!/usr/bin/env python3
"""windows_schemas.py: checks what the scripts write for Windows with the schemas that Microsoft publishes.

    windows_schemas.py fetch <folder>              gets the schemas (two public repositories, each at one fixed commit; MIT)
    windows_schemas.py check <folder> <file>...    AppxManifest.xml, a .msix, or a winget file (.yaml)

Needs git to fetch, xmllint for the packages, and the Python modules yaml and jsonschema for winget. The schemas are not kept in this repository.
"""
import json
import pathlib
import subprocess
import sys
import tempfile
import zipfile
from xml.etree import ElementTree

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import appx_manifest  # noqa: E402

SOURCES = {
    # tag v1.7
    "msix": ("https://github.com/microsoft/msix-packaging", "ab322965d64baf1448548cbe18139e8872d686f2", "resources/AppxPackaging"),
    # tag v1.9.25200
    "winget": ("https://github.com/microsoft/winget-cli", "d439036e04cacdca2137942df8869697be69f536", "schemas/JSON/manifests/v1.9.0"),
}


# Some expressions of the schemas are none of XML Schema, and xmllint refuses them: a range of characters that XML has no way to hold (but tab and
# the line ends), a word boundary at the start, and a look ahead (it forbids %i twice in the parameters of a shortcut, which we do not write);
# and two escapes that are none.
PATTERNS = ((r"\x01-\x1f", "&#x9;&#xA;&#xD;"), (r"\bms-resource:", "ms-resource:"), (r"((?!\%[Ii].*\%[Ii]).)*", ".*"), (r"\%", "%"), (r"\/", "/"))


class SchemaError(Exception):
    """The file is not what the schema says."""


def fetch(folder):
    for name, (url, commit, path) in SOURCES.items():
        target = pathlib.Path(folder) / name
        target.mkdir(parents=True, exist_ok=True)

        def git(*args, target=target):
            return subprocess.run(["git", "-C", str(target), *args], check=True, stdout=subprocess.PIPE, text=True).stdout.strip()

        if not (target / ".git").is_dir():
            git("init", "-q")
        if not (target / path).is_dir():
            git("sparse-checkout", "set", path)
            git("fetch", "-q", "--depth", "1", "--filter=blob:none", url, commit)
            git("-c", f"remote.origin.url={url}", "-c", "remote.origin.promisor=true", "-c", "remote.origin.partialclonefilter=blob:none", "checkout", "-q", "FETCH_HEAD")
        if git("rev-parse", "HEAD") != commit:
            raise SchemaError(f"{target} is not at {commit}")


def together(folder, work):
    """One schema that imports the ones of our namespaces and of every namespace that these name: the published files name each other without a
    place."""
    found, needed = {}, {}
    for path in (pathlib.Path(folder) / "msix" / SOURCES["msix"][2] / "Manifest" / "Schema").rglob("*.xsd"):
        root = ElementTree.parse(path).getroot()
        found[root.get("targetNamespace")] = (path, [e.get("namespace") for e in root.iter("{http://www.w3.org/2001/XMLSchema}import")])
    left = [uri for _, uri in appx_manifest.NAMESPACES]
    while left:
        space = left.pop()
        if space not in needed:
            needed[space], more = found[space]
            left += more
    rows = []
    for i, (space, path) in enumerate(sorted(needed.items())):
        text = path.read_text(encoding="utf-8-sig")
        for theirs, ours in PATTERNS:
            text = text.replace(theirs, ours)
        (pathlib.Path(work) / f"{i}.xsd").write_text(text, encoding="utf-8")
        rows.append(f'<xs:import namespace="{space}" schemaLocation="{i}.xsd"/>')
    out = pathlib.Path(work) / "all.xsd"
    out.write_text('<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">\n' + "\n".join(rows) + "\n</xs:schema>\n", encoding="utf-8")
    return out


def xmllint(schema, data, what):
    done = subprocess.run(["xmllint", "--nonet", "--noout", "--schema", str(schema), "-"], input=data, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if done.returncode:
        raise SchemaError(f"{what}: {done.stderr.decode('utf-8', 'replace').strip()[:1500]}")


def check_manifest(folder, data, what="AppxManifest.xml"):
    with tempfile.TemporaryDirectory(prefix="schemas-") as work:
        xmllint(together(folder, work), data, what)


def check_msix(folder, path):
    base = pathlib.Path(folder) / "msix" / SOURCES["msix"][2]
    with zipfile.ZipFile(path) as z:
        check_manifest(folder, z.read("AppxManifest.xml"), f"{path}: AppxManifest.xml")
        xmllint(base / "BlockMap" / "schema" / "BlockMapSchema.xsd", z.read("AppxBlockMap.xml"), f"{path}: AppxBlockMap.xml")
        xmllint(base / "[Content_Types]" / "opc-contentTypes.xsd", z.read("[Content_Types].xml"), f"{path}: [Content_Types].xml")


def check_winget(folder, text, what="winget"):
    import jsonschema
    import yaml
    data = yaml.load(text, Loader=yaml.BaseLoader)      # as winget reads it: every value a string first
    schema = pathlib.Path(folder) / "winget" / SOURCES["winget"][2] / f"manifest.{data.get('ManifestType')}.1.9.0.json"
    errors = sorted(jsonschema.Draft7Validator(json.loads(schema.read_text(encoding="utf-8"))).iter_errors(data), key=str)
    if errors:
        raise SchemaError(f"{what}: {'/'.join(map(str, errors[0].path))}: {errors[0].message[:500]}")


def main(argv):
    try:
        if argv[:1] == ["fetch"] and len(argv) == 2:
            fetch(argv[1])
        elif argv[:1] == ["check"] and len(argv) > 2:
            for name in argv[2:]:
                path = pathlib.Path(name)
                if path.suffix == ".msix":
                    check_msix(argv[1], path)
                elif path.suffix == ".yaml":
                    check_winget(argv[1], path.read_text(encoding="utf-8"), name)
                else:
                    check_manifest(argv[1], path.read_bytes(), name)
            print(f"{len(argv) - 2} files follow the schemas")
        else:
            print(__doc__, file=sys.stderr)
            return 2
    except (SchemaError, OSError, KeyError, subprocess.CalledProcessError, zipfile.BadZipFile) as e:
        print(f"windows_schemas: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
