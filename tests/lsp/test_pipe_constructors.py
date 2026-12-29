"""Apply the editor's actual replacement and run the emitted constructor."""

import subprocess
from pathlib import Path

import pytest

from .conftest import open_doc


@pytest.mark.parametrize('values,name,probe', [
    ('[4, 4, 2]', 'Set.fromArray', 'v instanceof Set && v.size === 2 && v.has(4)'),
    ('[((x: number) => x, "key")]', 'Map.fromArray', 'v instanceof Map && [...v.keys()][0](42) === 42'),
    ('[(1, (x: number) => x, "key")]', 'Set.fromArray', 'v instanceof Set && v.size === 1'),
    ('[("key", 7)]', 'Map.fromArray', 'v instanceof Map && v.get("key") === 7'),
    ('[("key", "text")]', 'URLSearchParams.fromArray', 'v.get("key") === "text"'),
    ('[4, 4, 2]', 'fromArray', 'v === 3'),
])
def test_pipe_constructor_insertion(lsp, request, tmp_path, values, name, probe):
    cli = Path(request.config.getoption('--tangi-bin')).resolve()
    entry = tmp_path / 'main.tg'
    local = 'fn fromArray(xs: Array<number>): number { Array.length(xs) }' if name == 'fromArray' else ''
    prefix = f'{local}\nconst input = {values}\nexport const answer = input |> '
    text = prefix + 'fromAr'
    uri = entry.as_uri()
    open_doc(lsp, uri, text)
    result = lsp.completion(uri, 2, len(text.splitlines()[2]))['result']
    items = result if isinstance(result, list) else result['items']
    item = next(item for item in items if item['label'] == name)
    if name != 'fromArray':
        assert not any(i['label'] == 'fromArray' for i in items)
        offered = {i['label'] for i in items}
        if name == 'Set.fromArray':
            assert 'Map.fromArray' not in offered
        if name != 'URLSearchParams.fromArray':
            assert 'URLSearchParams.fromArray' not in offered
    entry.write_text(prefix + item.get('insertText', name) + '\n')
    (tmp_path / 'package.json').write_text('{"type":"module"}')
    subprocess.run([cli, 'build', 'main.tg', '--emit', 'js', '--out-dir', 'out'], cwd=tmp_path, check=True)
    subprocess.run(['node', '--input-type=module', '-e',
                    'import { answer as v } from "./out/main.js"; if (!(' + probe + ')) process.exit(1)'],
                   cwd=tmp_path, check=True)
