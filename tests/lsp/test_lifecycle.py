"""The editor keeps the input pipe open until its server exits."""

from .conftest import LspClient


def test_exit_without_shutdown_is_unsuccessful(request):
    client = LspClient(request.config.getoption("--tangi-bin"))
    try:
        client.initialize()
        client.send("exit", notification=True)
        assert client.proc.wait(timeout=3) == 1
    finally:
        if client.proc.poll() is None:
            client.proc.kill()
            client.proc.wait()
