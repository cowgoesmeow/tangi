import importlib.util
from pathlib import Path
import tempfile
import tomllib
import unittest

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("installer", HERE / "install.py")
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class InstallerTests(unittest.TestCase):
    def test_preserves_other_languages_and_updates_idempotently(self):
        fragment = (HERE / "languages.toml").read_text()
        original = '# User config\n[[language]]\nname = "rust"\nauto-format = false\n'
        once = installer.configuration(original, fragment)
        self.assertEqual(installer.configuration(once, fragment), once)
        parsed = tomllib.loads(once)
        self.assertFalse(parsed["language"][0]["auto-format"])
        self.assertEqual(parsed["language-server"]["tangi"]["args"], ["lsp"])

    def test_refuses_unmanaged_configuration(self):
        for existing in ['[[language]]\nname="tangi"', '[language-server.tangi]\ncommand="custom"', '[[grammar]]\nname="tangi"']:
            with self.subTest(existing=existing), self.assertRaises(ValueError):
                installer.configuration(existing, (HERE / "languages.toml").read_text())

    def test_failed_build_leaves_configuration_unchanged(self):
        with tempfile.TemporaryDirectory() as temporary:
            target = Path(temporary)
            config = target / "languages.toml"
            config.write_text('# Keep this\n')
            with self.assertRaises(FileNotFoundError):
                installer.install(target, str(target / "missing-compiler"))
            self.assertEqual(config.read_text(), '# Keep this\n')
            self.assertFalse((target / "runtime").exists())

    def test_existing_or_edited_runtime_is_preserved(self):
        for existing in (True, False):
            with self.subTest(existing=existing), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                if existing:
                    installer.install(root, "cc")
                query = root / "runtime/queries/tangi/highlights.scm"
                query.parent.mkdir(parents=True, exist_ok=True)
                query.write_text("; personal highlights")
                with self.assertRaisesRegex(ValueError, "unmanaged or edited"):
                    installer.install(root, "cc")
                self.assertEqual(query.read_text(), "; personal highlights")
                self.assertEqual((root / "runtime/grammars/tangi.so").exists(), existing)

    def test_real_parser_install_and_reinstall(self):
        import ctypes
        with tempfile.TemporaryDirectory() as temporary:
            target = Path(temporary) / "helix"
            installer.install(target, "cc")
            installer.install(target, "cc")
            parser = ctypes.CDLL(str(target / "runtime/grammars/tangi.so"))
            parser.tree_sitter_tangi.restype = ctypes.c_void_p
            self.assertTrue(parser.tree_sitter_tangi())
            self.assertEqual((target / "runtime/queries/tangi/highlights.scm").read_bytes(),
                             (HERE / "runtime/queries/tangi/highlights.scm").read_bytes())
            tomllib.loads((target / "languages.toml").read_text())


if __name__ == "__main__":
    unittest.main()
