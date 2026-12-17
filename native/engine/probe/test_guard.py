"""Check the probe's guest-only boundary without importing any GUI code."""
import ast
from pathlib import Path
import unittest


class ProbeGuard(unittest.TestCase):
    def test_guest_check_precedes_setup_and_each_launch(self):
        source = Path(__file__).with_name("check.py").read_text(encoding="utf8")
        tree = ast.parse(source)
        execute = next(n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name == "execute")
        driver = next(n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == "Driver")
        init = next(n for n in driver.body if isinstance(n, ast.FunctionDef) and n.name == "__init__")
        check = ast.parse("require_desktop(real_input=True)").body[0]
        for entry in (execute, init):
            self.assertEqual(ast.dump(entry.body[0]), ast.dump(check), entry.name)


if __name__ == "__main__":
    unittest.main()
