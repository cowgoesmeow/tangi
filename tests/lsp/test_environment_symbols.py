from .conftest import completion_labels, def_locations, hover_text, open_and_diagnose


def test_runtime_declarations_follow_file_selection(lsp, tmp_path):
    declaration = tmp_path / 'globals.d.ts'
    declaration.write_text('/** Project build number */\ndeclare const buildNumber: number;\n')
    (tmp_path / 'tangi.jsonc').write_text('''{
      "environments": {
        "web": {"runtime":"browser", "types":["./globals.d.ts"]},
        "portable": "es"
      }
    }''')
    web = (tmp_path / 'build.web.tg').as_uri()
    shared = (tmp_path / 'build.tg').as_uri()
    source = 'export const version = buildNumber'
    pos = source.index('buildNumber')
    assert not open_and_diagnose(lsp, web, source).errors
    labels = completion_labels(lsp.completion(web, 0, pos + 4))
    assert 'buildNumber' in labels
    hover = hover_text(lsp.hover(web, 0, pos + 2))
    assert hover and 'buildNumber' in hover and 'web (browser)' in hover and 'suffix .web' in hover
    locations = def_locations(lsp.goto_definition(web, 0, pos + 2))
    assert locations and locations[0]['uri'] == declaration.as_uri()
    errors = open_and_diagnose(lsp, shared, source).errors
    assert any('portable' in error['message'] for error in errors)
    assert 'buildNumber' not in completion_labels(lsp.completion(shared, 0, pos + 4))
    assert not def_locations(lsp.goto_definition(shared, 0, pos + 2))
