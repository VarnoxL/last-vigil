"""Local hearing service. Run python -m brain [port] [--stub]."""
import argparse
import json
import urllib.request
from http.client import HTTPException
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODEL = "qwen3:8b"
SCHEMA = {
    "type": "object",
    "properties": {
        "believes": {"type": "boolean"},
        "will_repeat": {"type": "boolean"},
        "rewritten": {"type": "string"},
    },
    "required": ["believes", "will_repeat", "rewritten"],
}


def chat(**options):
    payload = dict(model=MODEL, stream=False, keep_alive=-1, think=False, **options)
    request = urllib.request.Request(
        "http://127.0.0.1:11434/api/chat", json.dumps(payload).encode(),
        {"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        return json.load(response)


def validate(data):
    h, t, c = data["hearer"], data["teller"], data["claim"]
    for value in (data["id"], data["tick"], h["id"], t["id"]):
        if type(value) is not int or value < 0:
            raise ValueError
    for value in (h["faith"], h["fear"], h["loyalty"], c["confidence"]):
        if type(value) not in (float, int) or not 0 <= value <= 1:
            raise ValueError
    for value in (h["station"], t["station"], c["proposition"], c["wording"]):
        if not isinstance(value, str) or not value.strip():
            raise ValueError


def stub(data):
    believes = data["claim"]["confidence"] >= 0.5
    return dict(believes=believes, will_repeat=believes, rewritten=data["claim"]["wording"])


def level(value):
    return "low" if value < 1/3 else "moderate" if value < 2/3 else "high"


def hear(data):
    h, t, c = data["hearer"], data["teller"], data["claim"]
    prompt = (
        f"You are {h['station']} #{h['id']} in a town awaiting a prophesied doom. "
        f"Your faith is {level(h['faith'])}, your fear is {level(h['fear'])}, "
        f"and your loyalty to the prophet is {level(h['loyalty'])}. "
        f"{t['station']} #{t['id']} tells you: {json.dumps(c['wording'])}. "
        f"The proposition is {c['proposition']} (confidence {c['confidence']:.0%}). "
        "Do you believe it (believes)? Would you pass it on (will_repeat)? "
        "Write how you would say it in your own voice in one short sentence "
        "(rewritten), even if you would keep quiet. Reply as JSON."
    )
    result = chat(messages=[{"role": "user", "content": prompt}], format=SCHEMA)
    decision = json.loads(result["message"]["content"])
    believes, repeat = decision["believes"], decision["will_repeat"]
    line = decision["rewritten"]
    if type(believes) is not bool or type(repeat) is not bool:
        raise ValueError
    if not isinstance(line, str) or not line.strip():
        raise ValueError
    return dict(believes=believes, will_repeat=repeat, rewritten=trim(line))


def trim(line):
    # ponytail: first line, capped at 240 chars. Splitting on "." would cut "St. Agnes" to "St.";
    # the prompt asks for one sentence, so trust it and only guard length.
    line = line.strip().splitlines()[0].strip()
    return line if len(line) <= 240 else line[:237].rsplit(" ", 1)[0] + "..."


class Handler(BaseHTTPRequestHandler):
    timeout = 10  # a client that sends less than its Content-Length can't pin a thread

    def do_GET(self):
        if self.path != "/health":
            self.send_error(404)
            return
        self.reply({"status": "ok"})

    def do_POST(self):
        if self.path != "/hear":
            self.send_error(404)
            return
        try:
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size <= 65536:
                raise ValueError
            data = json.loads(self.rfile.read(size))
            validate(data)
        except (KeyError, TypeError, ValueError, RecursionError):
            self.send_error(400, "Invalid hearing request")
            return
        try:
            decision = self.server.decide(data)
        except (OSError, HTTPException, KeyError, TypeError, ValueError, RecursionError):
            self.send_error(502, "Ollama hearing failed")
            return
        self.reply({"id": data["id"], **decision})

    def reply(self, payload):
        body = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("port", type=int, nargs="?", default=8765)
    parser.add_argument("--stub", action="store_true")
    args = parser.parse_args()
    if not args.stub:
        # Load before binding: until the model is warm, the port refuses instead of hanging.
        try:
            chat(messages=[])
        except OSError as e:
            raise SystemExit(f"can't preload {MODEL} from Ollama: {e}")
    with ThreadingHTTPServer(("127.0.0.1", args.port), Handler) as server:
        server.decide = stub if args.stub else hear
        print(f"brain listening on http://127.0.0.1:{server.server_port}/health", flush=True)
        server.serve_forever()
