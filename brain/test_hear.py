import json
import subprocess
import sys
import unittest
import urllib.error
import urllib.request

REQUEST = {
    "id": 17, "tick": 1000,
    "hearer": {"id": 7, "station": "Elder", "faith": 0.8, "fear": 0.3, "loyalty": 0.6},
    "teller": {"id": 12, "station": "Townsfolk"},
    "claim": {"proposition": "DoomIsReal(true)", "confidence": 0.62,
              "wording": "The prophecy is true and doom is coming."},
}


class HearingTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        process = subprocess.Popen(
            [sys.executable, "-m", "brain", "--stub", "0"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
        )
        cls.addClassCleanup(process.stdout.close)
        cls.addClassCleanup(process.wait)
        cls.addClassCleanup(process.terminate)
        cls.url = process.stdout.readline().split()[-1].removesuffix("/health")

    def test_health(self):
        with urllib.request.urlopen(self.url + "/health", timeout=5) as response:
            self.assertEqual(json.load(response), {"status": "ok"})

    def test_hear(self):
        for confidence, expected in [(0.5, True), (0.49, False)]:
            claim = dict(REQUEST["claim"], confidence=confidence)
            body = json.dumps(dict(REQUEST, claim=claim)).encode()
            with urllib.request.urlopen(self.url + "/hear", body, timeout=5) as response:
                self.assertEqual(response.status, 200)
                reply = json.load(response)
                self.assertEqual(reply, dict(id=17, believes=expected, will_repeat=expected,
                                             rewritten=claim["wording"]))
                self.assertIs(reply["believes"], expected)
                self.assertIs(reply["will_repeat"], expected)

    def test_malformed(self):
        for body in (b"{", b"{}", json.dumps(dict(REQUEST, id=True)).encode()):
            with self.assertRaises(urllib.error.HTTPError) as error:
                urllib.request.urlopen(self.url + "/hear", body, timeout=5)
            self.assertEqual(error.exception.code, 400)
            error.exception.close()
        with urllib.request.urlopen(self.url + "/health", timeout=5) as response:
            self.assertEqual(response.status, 200)
