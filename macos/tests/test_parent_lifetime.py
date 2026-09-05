"""Exercise the helper's control pipe without opening a picker or capturing pixels."""

from pathlib import Path
import select
import subprocess
import tempfile
import unittest


class ParentLifetimeTests(unittest.TestCase):
    def test_idle_helper_exits_when_parent_pipe_closes(self):
        with tempfile.TemporaryDirectory(prefix="teams-parent-lifetime-") as directory:
            temporary = Path(directory)
            main = temporary / "main.swift"
            main.write_text('''import Foundation
monitorParentLifetime()
FileHandle.standardOutput.write(Data("ready\\n".utf8))
dispatchMain()
''')
            executable = temporary / "parent-lifetime-test"
            source = Path(__file__).resolve().parents[1] / "ParentLifetime.swift"
            subprocess.run(["xcrun", "swiftc", str(source), str(main), "-o", str(executable)], check=True)
            helper = subprocess.Popen([str(executable)], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
            try:
                self.assertIsNotNone(helper.stdin)
                self.assertIsNotNone(helper.stdout)
                ready, _, _ = select.select([helper.stdout], [], [], 5)
                self.assertTrue(ready, "helper did not start its event loop")
                self.assertEqual(helper.stdout.readline(), b"ready\n")
                with self.assertRaises(subprocess.TimeoutExpired):
                    helper.wait(timeout=0.1)
                # Parent exit closes this write end even if Rust cleanup never runs.
                helper.stdin.close()
                self.assertEqual(helper.wait(timeout=2), 0)
            finally:
                if helper.poll() is None:
                    helper.kill()
                helper.wait()
                helper.stdin.close()
                helper.stdout.close()


if __name__ == "__main__":
    unittest.main()
