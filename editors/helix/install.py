#!/usr/bin/env python3
"""Install Tangi into a Helix config directory without fetching executable code."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

BEGIN = "# BEGIN Tangi managed integration\n"
END = "# END Tangi managed integration\n"


def configuration(existing, fragment):
    if existing.count(BEGIN) != existing.count(END) or existing.count(BEGIN) > 1:
        raise ValueError("Invalid Tangi managed markers; repair languages.toml before installing")
    if BEGIN in existing:
        start = existing.index(BEGIN)
        stop = existing.index(END)
        if stop < start:
            raise ValueError("Invalid Tangi managed marker order")
        existing = existing[:start] + existing[stop + len(END):]
    parsed = tomllib.loads(existing)
    if "tangi" in parsed.get("language-server", {}) or any(
        item.get("name") == "tangi"
        for key in ("language", "grammar") for item in parsed.get(key, [])
    ):
        raise ValueError("Existing unmanaged Tangi configuration; remove or merge it manually")
    result = existing.rstrip() + "\n\n" + BEGIN + fragment.rstrip() + "\n" + END
    tomllib.loads(result)
    return result


def install(destination, compiler):
    here = Path(__file__).resolve().parent
    grammar = here.parent / "tree-sitter-tangi"
    languages = destination / "languages.toml"
    merged = configuration(languages.read_text() if languages.exists() else "", (here / "languages.toml").read_text())
    if sys.platform == "win32":
        raise ValueError("Use Helix --grammar fetch/build with languages.toml on Windows")
    # Build first; a failed compiler never changes the user's configuration.
    with tempfile.TemporaryDirectory(prefix="tangi-helix-") as temporary:
        parser = Path(temporary) / "tangi.so"
        subprocess.run([compiler, "-shared", "-fPIC", "-O2", "-I", str(grammar / "src"),
                        str(grammar / "src/parser.c"), "-o", str(parser)], check=True)
        runtime = destination / "runtime"
        parsers = runtime / "grammars"
        queries = runtime / "queries/tangi"
        parsers.mkdir(parents=True, exist_ok=True)
        queries.mkdir(parents=True, exist_ok=True)
        # Atomic per-file replacement also works when updating a loaded grammar.
        targets = [(parser, parsers / "tangi.so"),
                   (here / "runtime/queries/tangi/highlights.scm", queries / "highlights.scm")]
        receipt = destination / ".tangi-runtime.json"
        owned = json.loads(receipt.read_text()) if receipt.exists() else {}
        for _, target in targets:
            if target.is_symlink() or (target.exists() and (
                    not target.is_file() or hashlib.sha256(target.read_bytes()).hexdigest() != owned.get(target.name))):
                raise ValueError(f"Refusing to overwrite unmanaged or edited file: {target}")
        hashes = {target.name: hashlib.sha256(source.read_bytes()).hexdigest() for source, target in targets}
        record = Path(temporary) / "receipt"
        record.write_text(json.dumps(hashes))
        for source, target in [*targets, (record, receipt)]:
            with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as staging:
                temporary_path = Path(staging.name)
            try:
                shutil.copyfile(source, temporary_path)
                os.replace(temporary_path, target)
            finally:
                temporary_path.unlink(missing_ok=True)
        with tempfile.NamedTemporaryFile(mode="w", dir=destination, delete=False) as staging:
            staging.write(merged)
            temporary_path = Path(staging.name)
        try:
            os.replace(temporary_path, languages)
        finally:
            temporary_path.unlink(missing_ok=True)
    print(f"Installed Tangi support in {destination}. Put tangi on PATH; check hx --health tangi.")
    print("If HELIX_RUNTIME is set, ensure it does not hide this config's runtime directory.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config-dir", type=Path, default=Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "helix")
    parser.add_argument("--cc", default=os.environ.get("CC", "cc"), help="C compiler executable")
    args = parser.parse_args()
    try:
        install(args.config_dir.expanduser().resolve(), args.cc)
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Tangi Helix installation failed: {error}\n")


if __name__ == "__main__":
    main()
