"""Check login timing without using a real account or opening WebKit."""

from pathlib import Path
import subprocess
import tempfile
import unittest


class LoginVerificationTests(unittest.TestCase):
    def test_waits_for_teams_and_serializes_retries(self):
        with tempfile.TemporaryDirectory(prefix="teams-login-verification-") as directory:
            temporary = Path(directory)
            main = temporary / "main.swift"
            main.write_text('''import Foundation
var verification = LoginVerification()
let teams = URL(string: "https://teams.cloud.microsoft/v2/")
let prompt = URL(string: "https://login.microsoftonline.com/common/SAS/ProcessAuth")
// Cookies at the Microsoft prompt must not dismiss "Stay signed in?".
assert(!verification.begin(url: prompt, hasAuth: true, now: 0))
assert(!verification.begin(url: nil, hasAuth: true, now: 0))
assert(!verification.begin(url: teams, hasAuth: false, now: 0))
assert(!verification.begin(url: URL(string: "https://teams.cloud.microsoft.example/"), hasAuth: true, now: 0))
assert(verification.begin(url: teams, hasAuth: true, now: 0))
// Cookie callbacks and polling cannot start concurrent bootstrap requests.
assert(!verification.begin(url: teams, hasAuth: true, now: 10))
verification.retry()
assert(!verification.begin(url: teams, hasAuth: true, now: 4))
assert(verification.begin(url: teams, hasAuth: true, now: 5))
verification.retry()
assert(!verification.begin(url: prompt, hasAuth: true, now: 10))
assert(verification.begin(url: teams, hasAuth: true, now: 10))
''')
            executable = temporary / "login-verification-test"
            source = Path(__file__).resolve().parents[1] / "LoginVerification.swift"
            subprocess.run(["xcrun", "swiftc", str(source), str(main), "-o", str(executable)], check=True)
            subprocess.run([str(executable)], check=True, timeout=5)


if __name__ == "__main__":
    unittest.main()
