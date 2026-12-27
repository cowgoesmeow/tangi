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
