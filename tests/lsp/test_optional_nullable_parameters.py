import pytest

from .conftest import open_and_diagnose


def test_optional_nullable_arguments_accept_three_states_and_legacy_options(lsp, tmp_path):
    (tmp_path / "package.json").write_text('{"name":"optional-nullable-parameters"}')
    (tmp_path / "wire.ts").write_text(
        "export function inspect(flag?: boolean | null, count?: number | null): string { return ''; }\n"
    )
    source = '''import trusted { inspect } from "./wire"
export fn patch(flag: Settable<boolean>, count: Settable<number>): string { inspect(flag, count) }
export fn legacy(flag: Option<boolean>, count: Option<number>): string { inspect(flag, count) }
export fn literal(): string { inspect(false, 0) }
export fn cleared(): string { inspect(Clear, Value(0)) }
export fn unchangedValue(): string { inspect(Unchanged, Value(0)) }
export fn omitted(): string { inspect() }
export fn bareLegacy(flag: Option<boolean>): string { flag |> inspect }
'''
    assert not open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), source).errors


def test_optional_nullable_arguments_reject_wrong_payload(lsp, tmp_path):
    (tmp_path / "package.json").write_text('{"name":"optional-nullable-invalid"}')
    (tmp_path / "wire.ts").write_text(
        "export function inspect(flag?: boolean | null): string { return ''; }\n"
    )
    source = '''import trusted { inspect } from "./wire"
export fn wrong(flag: Settable<string>): string { inspect(flag) }
'''
    assert open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), source).errors


def test_required_nullable_argument_accepts_null(lsp, tmp_path):
    (tmp_path / "package.json").write_text('{"name":"required-nullable"}')
    (tmp_path / "wire.ts").write_text(
        "export function inspect(value: string | null): string { return ''; }\n"
    )
    source = '''import trusted { inspect } from "./wire"
export fn cleared(): string { inspect(null) }
export fn literal(): string { inspect("value") }
export fn nullable(value: string | null): string { inspect(value) }
'''
    uri = (tmp_path / "main.fl").as_uri()
    assert not open_and_diagnose(lsp, uri, source).errors


@pytest.mark.parametrize("body", ["inspect(value)", "inspect()", "inspect(None)", "value |> inspect"])
def test_required_nullable_argument_rejects_absence(lsp, tmp_path, body):
    (tmp_path / "package.json").write_text('{"name":"required-nullable-option"}')
    (tmp_path / "wire.ts").write_text(
        "export function inspect(value: string | null): string { return ''; }\n"
    )
    source = f'''import trusted {{ inspect }} from "./wire"
export fn absent(value: Option<string>): string {{ {body} }}
'''
    assert open_and_diagnose(lsp, (tmp_path / "main.fl").as_uri(), source).errors
