from .conftest import completion_labels, def_locations, diag_errors, hover_text, open_and_diagnose


CONFIG = '''import { defineConfig } from "tangi/config"
const config = defineConfig({
    environments: { web: { runtime: "browser", include: ["src/**/*.tg"] } },
})
export default config
'''


def test_native_config_is_not_an_application_module(lsp, tmp_path):
    uri = (tmp_path / 'tangi.config.tg').as_uri()
    assert not open_and_diagnose(lsp, uri, CONFIG).errors
    assert 'defineConfig' in completion_labels(lsp.completion(uri, 0, 12))
    start = CONFIG.splitlines()[0].index('tangi/')
    module, = lsp.completion(uri, 0, start + len('tangi/'))['result']
    assert module['textEdit']['newText'] == 'tangi/config'
    assert module['textEdit']['range']['start']['character'] == start
    assert 'static' in hover_text(lsp.hover(uri, 1, 17))
    definition = def_locations(lsp.goto_definition(uri, 1, 17))
    assert definition and definition[0]['uri'] == uri and definition[0]['range']['start']['line'] == 0
    line = CONFIG.splitlines()[2]
    for key in ['environments', 'runtime', 'include', 'browser']:
        assert key in completion_labels(lsp.completion(uri, 2, line.index(key) + 2))
    assert 'profile' in hover_text(lsp.hover(uri, 2, line.index('runtime') + 1))


def test_native_config_checks_buffer_instead_of_disk(lsp, tmp_path):
    path = tmp_path / 'tangi.config.tg'
    path.write_text(CONFIG)
    errors = open_and_diagnose(lsp, path.as_uri(), CONFIG.replace('browser', 'unknown')).errors
    assert any('runtime' in e['message'] for e in errors)


def test_native_config_suggests_runtime_for_unsaved_typo(lsp, tmp_path):
    uri = (tmp_path / 'tangi.config.tg').as_uri()
    errors = open_and_diagnose(lsp, uri, CONFIG.replace('browser', 'browesr')).errors
    assert any('did you mean "browser"?' in e['message'] for e in errors)


def test_native_config_warns_without_loading_sibling_jsonc(lsp, tmp_path):
    (tmp_path / 'tangi.jsonc').write_text('invalid JSONC')
    result = open_and_diagnose(lsp, (tmp_path / 'tangi.config.tg').as_uri(), CONFIG)
    assert not result.errors
    assert any(d['severity'] == 2 and 'ignoring' in d['message'] and 'tangi.jsonc' in d['message']
               for d in result.all)


def test_native_config_save_rechecks_open_app(lsp, tmp_path):
    config = tmp_path / 'tangi.config.tg'
    config.write_text(CONFIG)
    uri = (tmp_path / 'main.tg').as_uri()
    assert not open_and_diagnose(lsp, uri, 'export const title = document.title').errors
    config.write_text(CONFIG.replace('browser', 'es'))
    lsp.send('workspace/didChangeWatchedFiles', {
        'changes': [{'uri': config.as_uri(), 'type': 2}]
    }, notification=True)
    messages = lsp.collect_notifications('textDocument/publishDiagnostics', uri=uri, timeout=5)
    assert any('document' in d['message'] for d in diag_errors(messages[-1:]))
