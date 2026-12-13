"""Real, opt-in guest UI exercise. Never post events through the host desktop."""

import base64
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from ipaddress import IPv4Address
import json
from pathlib import Path
import secrets
import subprocess
import threading
import time


@contextmanager
def fixture(host, marker):
    address = IPv4Address(host)
    if not address.is_private or address.is_loopback or address.is_unspecified:
        raise ValueError("Supply the private IPv4 address of the VM NAT bridge")
    path = f"/{secrets.token_hex(16)}/Moltis.pdf"
    pdf = subprocess.run(
        ["/usr/sbin/cupsfilter", "-i", "text/plain", "-m", "application/pdf", "-"],
        input=f"\n\n    Moltis Virtual Mac\n\n    Browser to Preview\n\n    Document {marker}\n".encode(),
        capture_output=True, check=True, timeout=10,
    ).stdout
    served = threading.Event()

    class Document(BaseHTTPRequestHandler):
        timeout = 3

        def log_message(self, *args):
            pass

        def do_GET(self):
            if self.path != path:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/pdf")
            self.send_header("Content-Disposition", 'attachment; filename="Moltis.pdf"')
            self.send_header("Content-Length", str(len(pdf)))
            self.end_headers()
            self.wfile.write(pdf)
            served.set()

    with ThreadingHTTPServer((str(address), 0), Document) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://{address}:{server.server_port}{path}", served
        finally:
            server.shutdown()
            worker.join()


def binding(state):
    return {key: state[key] for key in ("supervisorID", "bootID", "leaseID", "generation")}


def browser_proof(rpc, state, host, output, root):
    reader = root / "read-screen"
    subprocess.run(["xcrun", "swiftc", Path(__file__).with_name("ReadScreen.swift"), "-o", reader],
                   check=True, timeout=60)
    grant = binding(state)

    def tool(op, **params):
        reply = rpc("agentTool", binding=grant, input=dict(op=op, **params))
        if not reply.get("ok"):
            raise RuntimeError(f"Guest refused {op}: {reply.get('error')}")
        return reply

    def key(name, *modifiers):
        tool("key", key=name, modifiers=modifiers)

    def screen(name, *required, watch=False):
        deadline = time.monotonic() + 60
        while True:
            # The first capture at login can outlast the helper deadline.
            # A fresh screenshot is safe. Never retry a mutating action.
            route = {} if watch else {"binding": grant}
            frame = rpc("observe" if watch else "agentTool", input={"op": "screenshot"}, check=False, **route)
            if frame and frame.get("requestError") == "Guest agent timed out" and time.monotonic() < deadline:
                continue
            if not frame or not frame.get("ok"):
                raise RuntimeError(f"Guest screenshot failed: {str(frame)[:150]}")
            png = base64.b64decode(frame["png"], validate=True)
            labels = json.loads(subprocess.run([reader], input=png, capture_output=True,
                                               check=True, timeout=60).stdout)
            text = " ".join(label["text"] for label in labels).casefold()
            if all(word.casefold() in text for word in required):
                (output / f"{name}.png").write_bytes(png)
                print(f"Verified {name}", flush=True)
                return labels, frame["width"], frame["height"]
            if time.monotonic() > deadline:
                (output / "failure.png").write_bytes(png)
                raise TimeoutError(f"Guest did not show {name}. Inspect failure.png")
            time.sleep(0.3)

    hello = tool("hello")
    if not (hello["accessibility"] and hello["screen_recording"]):
        raise RuntimeError("Grant both permissions in the disposable base first")
    marker = "".join(secrets.choice("23456789") for _ in range(6))
    screen("desktop", "Finder")
    key("space", "cmd")
    screen("spotlight", "Spotlight")
    tool("type", text="Safari")
    screen("launch", "Safari", "Open")
    key("return")
    screen("safari", "Safari", "Search or enter website name")
    with fixture(host, marker) as (url, served):
        key("l", "cmd")
        tool("type", text=url)
        key("return")
        prompt = ("Safari", "allow downloads", host, "Cancel", "Allow")
        screen("download-prompt", *prompt)
        human = rpc("takeControl", generation=grant["generation"])
        stale = {"op": "key", "key": "escape", "modifiers": []}
        assert rpc("agentTool", binding=grant, input=stale, check=False)["requestError"]
        labels, width, height = screen("watch", *prompt, watch=True)
        allow = next(label for label in labels if label["text"] == "Allow")
        click = rpc("humanInput", generation=human["generation"], input={
            "op": "click", "x": round(allow["x"] * width), "y": round(allow["y"] * height),
        })
        assert click["ok"]
        resumed = rpc("returnControl", generation=human["generation"])
        assert rpc("agentTool", binding=grant, input=stale, check=False)["requestError"]
        grant = binding(resumed)
        assert all(grant[key] == state[key] for key in ("supervisorID", "bootID", "leaseID"))
        assert served.wait(10), "Safari did not fetch the fixture"

    key("l", "cmd", "option")
    labels, width, height = screen("downloads", "Moltis.pdf", "Downloads", "Clear")
    # In Safari 26 the magnifier is 9 points left of Clear's center,
    # between the filename and size. The socket takes Retina pixels.
    clear = next(label for label in labels if label["text"] == "Clear")
    file = next(label for label in labels if label["text"] == "Moltis.pdf")
    scale = hello["scale"]
    tool("click", x=round(clear["x"] * width - 9 * scale), y=round(file["y"] * height + 6 * scale))
    screen("finder", "Finder", "Moltis.pdf")
    key("o", "cmd")
    labels, _, _ = screen("preview", "Preview", "Moltis.pdf", f"Document {marker}")
    assert any(label["y"] < 0.05 and label["text"].startswith("Preview") for label in labels)
    assert binding(rpc()) == grant
