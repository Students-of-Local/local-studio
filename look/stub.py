import json, re, socketserver, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODEL = "claude-haiku-5-5"
SUM = [
    {"label": "alpha", "prompt": "Read alpha.txt in the current folder and report the number in it."},
    {"label": "beta", "prompt": "Read beta.txt in the current folder and report the number in it."},
]
SLOW = [
    {"label": "one", "prompt": "Run `sleep 120` with bash, then write done into one.txt.", "scope": ["one.txt"]},
    {"label": "two", "prompt": "Run `sleep 120` with bash, then write done into two.txt.", "scope": ["two.txt"]},
]


def text_of(message):
    content = message.get("content") or ""
    return content if isinstance(content, str) else " ".join(part.get("text", "") for part in content)


def script(asked, jobs):
    guide = open(re.search(r"Run this as a swarm: read (.+?) and follow it", asked)[1]).read()
    body = re.search(r"```js\n(.*?)\n```", guide, re.S)[1]
    models = re.search(r"```js\n(const worker.*?)\n```", asked, re.S)[1]
    meta, rest = body.split("\n", 1)
    return meta + "\n" + models + "\n" + re.sub(r"const jobs = .*", lambda _: "const jobs = " + json.dumps(jobs) + ";", rest, count=1)


def answer(system, asked, fresh, tools):
    if "PASS or FAIL" in system or "<condition>" in asked:
        return "PASS"
    if not tools:
        return "Swarm check"
    if "Check these notes against the request" in asked:
        return "Confirmed: alpha.txt holds 17 and beta.txt holds 25. Nothing disagrees."
    if "Read only this request. Give the strongest" in asked:
        return "The strongest objection: a file may hold more than one number. Printing both files settles it."
    if "Run this as a swarm: read" in asked:
        if not fresh:
            return "The swarm started. I will answer when its result arrives."
        slow = "sleep 120" in asked
        return "workflow", {"script": script(asked, SLOW if slow else SUM), "args": asked.split("\n\nRun this as a swarm")[0]}
    if "job:workflow-" in asked:
        if "cancel" in asked.lower() or "aborted" in asked:
            return "The swarm was stopped at your request. Starting it again is your decision."
        return "The sum is **42** (17 + 25). The challenger objected that a file may hold more than one number; the inspector confirmed both."
    file = re.search(r"\n\nRead (alpha|beta)\.txt", asked)
    if file:
        return ("read", {"path": file[1] + ".txt"}) if fresh else f"{file[1]}.txt holds {'17' if file[1] == 'alpha' else '25'}."
    if "Run `sleep 120` with bash, then write done" in asked:
        field = (tools["bash"].get("required") or ["command"])[0]
        return ("bash", {field: "sleep 120"}) if fresh else "Done."
    command = re.search(r"run exactly this command once: `([^`]+)`", asked)
    if command and fresh and "bash" in tools:
        field = (tools["bash"].get("required") or ["command"])[0]
        return "bash", {field: command[1]}
    word = re.search(r"only the word (\w+)", asked)
    return word[1] if word else "This is the stand-in model."


class Stub(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        body = json.dumps({"object": "list", "data": [{"id": MODEL, "object": "model"}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        messages = request["messages"]
        system = " ".join(text_of(m) for m in messages if m["role"] in ("system", "developer"))
        users = [text_of(m) for m in messages if m["role"] == "user"]
        asked = users[-1] if users else ""
        fresh = messages[-1]["role"] == "user"
        tools = {t["function"]["name"]: t["function"].get("parameters", {}) for t in request.get("tools", [])}
        reply = answer(system, asked, fresh, tools)
        print(json.dumps({"asked": asked[:300], "fresh": fresh, "tools": len(tools), "reply": reply if isinstance(reply, str) else reply[0]}), flush=True)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Connection", "close")
        self.end_headers()

        def send(delta, finish=None, usage=None):
            chunk = {"id": "stub", "object": "chat.completion.chunk", "model": request["model"], "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
            if usage:
                chunk["usage"] = usage
            self.wfile.write(b"data: " + json.dumps(chunk).encode() + b"\n\n")
            self.wfile.flush()

        usage = {"prompt_tokens": 1000, "completion_tokens": 50, "total_tokens": 1050}
        send({"role": "assistant"})
        if isinstance(reply, str):
            if reply not in ("PASS", "Swarm check"):
                time.sleep(3)
            for word in reply.split(" "):
                send({"content": word + " "})
                time.sleep(0.05)
            send({}, "stop", usage)
        else:
            name, arguments = reply
            send({"tool_calls": [{"index": 0, "id": f"call_{time.time_ns()}", "type": "function", "function": {"name": name, "arguments": json.dumps(arguments)}}]})
            send({}, "tool_calls", usage)
        self.wfile.write(b"data: [DONE]\n\n")
        self.close_connection = True


class Server(ThreadingHTTPServer):
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]

    def handle_error(self, *_):
        pass


Server(("127.0.0.1", int(sys.argv[1])), Stub).serve_forever()
