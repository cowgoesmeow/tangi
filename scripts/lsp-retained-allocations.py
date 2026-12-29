"""Linux/glibc allocation attribution: uv run --with pytest python scripts/lsp-retained-allocations.py BINARY.

Counts requested live malloc/calloc/realloc/aligned bytes, not RSS or estimates.
Profiler tables are static and excluded. Backtrace-internal allocations are excluded.
Use only for bounded attribution, never latency comparisons.
"""
import collections
import hashlib
import json
import os
from pathlib import Path
import signal
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tests/lsp"))
from conftest import LspClient, diag_errors


def main():
    binary = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix="tangi-retained-") as temporary:
        root = Path(temporary)
        candidate = root / "tangi"
        shutil.copy2(binary, candidate)
        binary = candidate
        library = root / "allocations.so"
        subprocess.run(["cc", "-shared", "-fPIC", "-g", "-O2", "-o", str(library),
                        str(ROOT / "scripts/lsp-retained-allocations.c")], check=True)
        # Validate exact live-byte accounting before measuring a real process.
        fixture = root / "accounting.c"
        fixture.write_text(
            "#include <stdlib.h>\n#include <signal.h>\n"
            "int main(void) { char *p = malloc(123457); p[0] = 1;\n"
            "raise(SIGUSR1); void *first = malloc(1); free(first); free(p);\n"
            "raise(SIGUSR1); void *second = malloc(1); free(second); return 0; }\n")
        probe = root / "accounting"
        subprocess.run(["cc", "-O0", str(fixture), "-o", str(probe)], check=True)
        accounting = root / "accounting-snapshot"
        subprocess.run([str(probe)], env={**os.environ, "LD_PRELOAD": str(library),
            "TANGI_ALLOC_OUTPUT": str(accounting)}, check=True)
        totals = []
        for index in range(2):
            lines = Path(f"{accounting}.{index}").read_text().splitlines()
            assert lines[0] == "dropped 0", lines[0]
            totals.append(sum(int(line.split()[0]) for line in lines[1:]))
        assert totals[0] - totals[1] == 123457, totals
        # A dropped pointer must not hang free() after churn fills every slot.
        fixture.write_text(
            '#include "lsp-retained-allocations.c"\n'
            'int main(void) { entered = 1;\n'
            '  for (unsigned i = 0; i < SLOTS; ++i) allocations[i].pointer = (void *)1;\n'
            '  forget(&snapshot); return 0; }\n')
        subprocess.run(["cc", "-O0", "-I", str(ROOT / "scripts"), str(fixture), "-o", str(probe)], check=True)
        subprocess.run([str(probe)], check=True, timeout=5)
        (root / "package.json").write_text("{}")
        output = root / "snapshot"
        old = {key: os.environ.get(key) for key in ["LD_PRELOAD", "TANGI_ALLOC_OUTPUT"]}
        os.environ["LD_PRELOAD"] = str(library)
        os.environ["TANGI_ALLOC_OUTPUT"] = str(output)
        client = LspClient(str(binary))
        for key, value in old.items():
            if value is None:
                os.environ.pop(key)
            else:
                os.environ[key] = value
        snapshots = []
        try:
            client.initialize()
            def sample(label):
                os.kill(client.proc.pid, signal.SIGUSR1)
                request = client.send("workspace/symbol", {"query": "f"})
                assert client.wait_response(request, timeout=10), label
                snapshot = Path(f"{output}.{len(snapshots)}")
                lines = snapshot.read_text().splitlines()
                assert lines[0] == "dropped 0", lines[0]
                rows = [(int(parts[0]), int(parts[1]), tuple(int(frame, 16) for frame in parts[2:]))
                        for line in lines[1:] if (parts := line.split())]
                snapshots.append((label, rows))
            sample("initialized")
            source = "\n".join(f"export fn f{i}(value: number): number {{ value + {i} }}" for i in range(16))
            uris = [(root / f"document-{i}.tg").as_uri() for i in range(64)]
            def publish(uri, version):
                notifications = client.collect_notifications("textDocument/publishDiagnostics", timeout=10, settle=0, uri=uri)
                assert any(n["params"].get("version") == version for n in notifications), (uri, version)
                assert not diag_errors(notifications), notifications
            for uri in uris:
                client.open_doc(uri, source)
                publish(uri, 1)
            sample("64-open")
            for version in range(2, 6):
                for uri in uris:
                    client.send("textDocument/didChange", {"textDocument": {"uri": uri, "version": version},
                        "contentChanges": [{"text": source + f"\nconst revision = {version}\n"}]}, notification=True)
                    publish(uri, version)
            sample("64-after-four-churns")
            for uri in uris:
                client.send("textDocument/didClose", {"textDocument": {"uri": uri}}, notification=True)
                closed = client.collect_notifications("textDocument/publishDiagnostics", timeout=10, settle=0, uri=uri)
                assert closed, uri
            sample("closed")
            maps = Path(f"/proc/{client.proc.pid}/maps").read_text().splitlines()
            regions = []
            for line in maps:
                parts = line.split()
                if len(parts) >= 6 and parts[-1] == str(binary):
                    start, end = [int(value, 16) for value in parts[0].split("-")]
                    regions.append((start, end, int(parts[2], 16)))
            addresses = {frame for _, rows in snapshots for _, _, frames in rows for frame in frames
                         if any(start <= frame < end for start, end, _ in regions)}
            addresses = sorted(addresses)
            load_base = next(start for start, _, offset in regions if offset == 0)
            relative = [frame - load_base - 1 for frame in addresses]
            symbols = subprocess.check_output(["addr2line", "-C", "-f", "-e", str(binary),
                *[hex(address) for address in relative]], text=True).splitlines()
            names = {address: symbols[index * 2] for index, address in enumerate(addresses)}
            report = {"binarySha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                      "documents": 64, "functionsPerDocument": 16, "churnRounds": 4, "snapshots": []}
            for label, rows in snapshots:
                groups = collections.Counter()
                for size, count, frames in rows:
                    owners = [names[frame] for frame in frames if frame in names]
                    owner = next((name for name in owners if name.startswith(("tangi_", "tsrs_"))),
                                 owners[-1] if owners else "non-candidate runtime")
                    groups[owner] += size
                report["snapshots"].append({"stage": label, "liveRequestedBytes": sum(row[0] for row in rows),
                    "liveAllocations": sum(row[1] for row in rows), "topAllocationStacks": groups.most_common(12)})
            print(json.dumps(report, indent=2))
        finally:
            client.shutdown()


if __name__ == "__main__":
    main()
