#!/usr/bin/env python3
"""Exercise the native macOS Traffic UI against demo and loopback traffic.

Build with `cargo build --locked --features gpui-kit/driver` first. Only the
child process uses the temporary profile; no system proxy or CA setup is needed.
"""
import contextlib
import http.client
import http.server
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import threading
import time


@contextlib.contextmanager
def launch(binary, archive=None, *, fresh=False, broken_backup=False):
    with tempfile.TemporaryDirectory(prefix="jetman-smoke-") as home:
        profile = Path(home) / "Library/Application Support/app.justus.JetMan"
        profile.mkdir(parents=True)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        prefs = {"proxy_port": port, "restore_session": archive is not None,
                 "allow_lan": False, "mcp_enabled": False, "inspector_height": 430}
        if archive is not None:
            (profile / "session.jman.json").write_text(json.dumps(archive))
        if broken_backup:
            # Invalid JSON cannot request an OS write, even during automatic recovery.
            (profile / "system_proxy_backup.json").write_text("{")
        (profile / "preferences.json").write_text(json.dumps(prefs))
        env = dict(os.environ, HOME=home, GPUI_KIT_DRIVER="stdin",
                   GPUI_KIT_DRIVER_SIZE="1280x820", JETMAN_LANG="en",
                   JETMAN_DEMO="1" if archive is None and not fresh else "0", JETMAN_PAGE="traffic",
                   JETMAN_INSPECTOR_TAB="overview")
        if fresh:
            env.pop("JETMAN_PAGE", None)
        with subprocess.Popen([binary], env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as app:
            def send(command):
                print(command, file=app.stdin, flush=True)
                if not select.select([app.stdout], [], [], 10)[0]:
                    raise TimeoutError(f"GPUI driver timed out on {command!r}")
                line = app.stdout.readline()
                if not line:
                    raise RuntimeError(f"JetMan exited while handling {command!r}")
                reply = json.loads(line)
                if not reply["ok"]:
                    raise RuntimeError(f"{command}: {reply}")
                return reply

            try:
                send("frame 3")
                yield send, port
                send("quit")
                app.wait(timeout=5)
                if app.returncode:
                    raise RuntimeError(f"JetMan exited with {app.returncode}")
            finally:
                if app.poll() is None:
                    app.kill()


def exercise_pending_recovery(binary):
    """A prior capture may still depend on a proxy that isn't available yet."""
    with launch(binary, fresh=True, broken_backup=True) as (send, port):
        def wait_for(name):
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline:
                found = send(f"find id:{name}")["elements"]
                if found:
                    return found[0]
                send("frame 3")
            raise TimeoutError(f"Expected {name} to appear")

        def verify_blocked():
            wait_for("start-recover")
            assert not send("find id:start-system")["elements"]
            with socket.socket() as probe:
                probe.settimeout(2)
                assert probe.connect_ex(("127.0.0.1", port)) != 0

        verify_blocked()
        send("click id:start-recover")
        verify_blocked()
        send("click id:record-toggle")
        assert wait_for("record-toggle")["label"] == "Paused"
        send("click id:start-archive")
        assert wait_for("start-archive")["label"] == "Confirm and archive"
        verify_blocked()
        if subprocess.run(["pgrep", "-ix", "jetman"], capture_output=True).stdout.count(b"\n") > 1:
            print("PASS: pending recovery blocks capture (archive skipped with another JetMan open)")
            return
        send("click id:start-archive")
        wait_for("start-test")
        assert not send("find id:start-recover")["elements"]
        assert wait_for("record-toggle")["label"] == "Paused"
        with contextlib.closing(http.client.HTTPConnection("127.0.0.1", port, timeout=3)) as client:
            client.request("GET", "http://jetman.test/jetman-check")
            assert client.getresponse().status == 503, "Listener unexpectedly started recording"
        send("click id:start-test")
        wait_for("fold-res-$")
        assert len(send("find role:row")["elements"]) == 1
        print("PASS: recovery blocks capture until resolved and keeps recording paused on restart")


def exercise_start(binary):
    """Follow the first-run guide without changing the OS or the clipboard."""
    with launch(binary, fresh=True) as (send, _):
        def element(name):
            found = send(f"find id:{name}")["elements"]
            assert len(found) == 1, (name, len(found))
            return found[0]

        def wait_for(name):
            deadline = time.monotonic() + 8
            while not send(f"find id:{name}")["elements"]:
                if time.monotonic() >= deadline:
                    raise TimeoutError(f"Expected {name} to appear")
                send("frame 3")
            return element(name)

        assert element("nav-start")["selected"]
        assert element("start-desktop")["selected"]
        assert not send("find id:start-browser")["elements"]
        send("click id:start-mobile")
        element("mobile-traffic")
        assert element("mobile-physical")["selected"]
        assert element("mobile-ios")["selected"]
        send("click id:mobile-simulator")
        element("copy-virtual-check")
        send("click id:mobile-https")
        element("copy-sim-cmd")
        send("click id:mobile-android")
        element("copy-adb-cmd")
        send("click id:mobile-https")
        element("copy-download")
        assert not send("find id:copy-portal-url")["elements"]
        send("click id:mobile-physical")
        assert element("mobile-android")["selected"]
        element("toggle-allow-lan")
        assert not send("find id:copy-download")["elements"]
        send("click id:nav-start")
        send("click id:start-tls")
        element("ca-toggle-tls")
        send("click id:settings-sec-4")
        # JETMAN_LANG selects the launch locale only. All choices must still
        # change the live UI, including during an explicitly localized launch.
        for tag, label in [("zh-CN", "开始抓包"), ("zh-TW", "開始擷取"),
                           ("ja", "キャプチャを開始"), ("ko", "캡처 시작"),
                           ("system", None), ("en", "Start capture")]:
            send(f"click id:lang-{tag}")
            assert element(f"lang-{tag}")["selected"]
            if label:
                assert element("nav-start")["label"] == label
        print("PASS: physical and simulated device guides and live language switching")
        send("click id:nav-start")
        send("click id:record-toggle")
        assert element("record-toggle")["label"] == "Paused"
        send("click id:start-test")
        fold = wait_for("fold-res-$")["bounds"]
        assert element("record-toggle")["label"] == "Recording"
        assert element("itab-Response")["selected"]
        rows = send("find role:row")["elements"]
        assert len(rows) == 1 and rows[0]["selected"]
        assert rows[0]["label"] == "GET jetman.test/jetman-check · 200 · HTTP/1.1"
        element("header-res-0-name")
        element("header-res-0-value")
        print("PASS: first launch, guided setup and a real local check while paused")

        # Select parts of two lines, then every visible line. The accessibility
        # value is a byte count, so neither the test nor the logs need the body.
        x, y = int(fold["x"]), int(fold["y"])
        send(f"drag {x+30} {y+28} {x+132} {y+50} steps=10")
        selected = int(element("pretty-text-res")["value"])
        assert 18 < selected < 57, selected
        send("key cmd-a")
        assert element("pretty-text-res")["value"] == "57"
        send("click id:fold-res-$")
        assert element("pretty-text-res")["value"] == "0"
        send("click id:fold-res-$")
        print("PASS: Pretty cross-line mouse selection, select all and fold reset")


def exercise(send, port):
    def element(name):
        found = send(f"find id:{name}")["elements"]
        if len(found) != 1:
            raise AssertionError(f"Expected one {name}, found {len(found)}")
        return found[0]

    def count(shown, total=7):
        actual = element("traffic-count")["label"]
        expected = f"{shown} / {total} reqs"
        if actual != expected:
            raise AssertionError(f"Expected {expected}, got {actual}")

    def click(name):
        send("click id:" + name)

    def choose(facet, *values):
        click("trigger-filter." + facet)
        for value in values:
            click("filter-option-" + value)
        send("key escape")

    def selected():
        return [row["label"] for row in send("find role:row")["elements"] if row["selected"]]

    count(7)
    click("trigger-filter.proto")
    assert {e["label"] for e in send("find role:checkbox")["elements"]} == {
        "HTTP/1.1", "HTTP/2", "WebSocket", "SSE", "GraphQL", "gRPC", "MCP", "HTTPS tunnel"
    }
    click("filter-option-TUNNEL")
    count(0)
    click("filter-option-GQL")
    click("filter-option-WS")
    count(2)
    click("clear-facet")
    send("key escape")
    count(7)
    click("qsort-method")
    send("click id:qsort-host mods=shift")
    click("host-sel-api.shop.dev")
    send("click id:host-sel-grpc.shop.dev mods=shift")
    count(4)
    click("trigger-filter.host")
    send("type GRPC")
    assert element("filter-option-grpc.shop.dev")["checked"]
    assert send("find id:filter-option-api.shop.dev")["count"] == 0
    send("key escape")
    choose("proto", "HTTP/1.1", "HTTP/2")
    count(2)
    choose("method", "POST")
    choose("status", "422")
    count(1)
    assert selected() == ["POST api.shop.dev/v1/checkout · 422 · HTTP/1.1"]
    click("toggle-filter-bar")
    send("key cmd-f")
    send("type path:/orders")
    count(0)
    assert send("find id:inspect-compose")["count"] == 0
    click("empty-reset-filters")
    count(7)
    assert element("qsort-host")["selected"] and element("qsort-method")["selected"]
    click("toggle-filter-bar")
    choose("status", "4xx")
    click("nav-compose")
    click("compose-open-traffic")
    count(7)
    assert selected() == ["GET api.shop.dev/v1/orders/48210 · 200 · HTTP/2"]
    assert element("itab-Response")["selected"]
    click("df-mutated")
    count(1)
    click("filter-clear-all")
    click("pin-host-api.shop.dev")
    assert element("df-pinned")["bounds"]["y"] < element("host-sel-api.shop.dev")["bounds"]["y"]
    assert element("host-sel-api.shop.dev")["bounds"]["y"] < element("tmode-Domains")["bounds"]["y"]
    click("df-pinned")
    count(3)
    click("tmode-Apps")
    click("app-sel-Chrome")
    count(1)
    click("filter-clear-all")
    click("pin-app-Chrome")
    click("tmode-Domains")
    for name in ("app-sel-Chrome", "host-sel-api.shop.dev"):
        assert element(name)["bounds"]["y"] < element("tmode-Apps")["bounds"]["y"]
    click("df-pinned")
    click("pin-app-Chrome")
    count(3)
    click("pin-host-api.shop.dev")
    count(7)
    assert not send("find id:df-pinned")["elements"]
    assert element("host-sel-api.shop.dev")["bounds"]["y"] > element("tmode-Domains")["bounds"]["y"]
    print("PASS: pinned hosts and apps share one separate section above both tabs")
    print("PASS: menus, search, sort, tree, selection, empty state and Compose")

    # A hidden overlay scrollbar used to steal clicks from the empty header.
    click("qsort-reset")
    send("resize 900 600")
    click("header-split-toggle")
    before = element("trigger-filter.status")["bounds"]
    choose("status", "5xx")
    assert element("trigger-filter.status")["bounds"] == before
    count(0)
    header = element("sort-Started")["bounds"]
    reset = element("empty-reset-filters")["bounds"]
    send(f"scroll {int(header['x'] + 10)} {int(header['y'] + 10)} -800 0")
    send("frame 3")
    assert element("empty-reset-filters")["bounds"] == reset
    click("sort-Duration")
    assert element("qsort-dur")["selected"]
    click("empty-reset-filters")
    count(7)
    assert element("qsort-dur")["selected"]
    click("toggle-split-layout")
    send("resize 1280 820")
    click("qsort-reset")
    click("clear-all")
    count(0, 0)
    print("PASS: minimum window, scrollable empty header and sort after reset")

    pending = threading.Event()
    release = threading.Event()
    replayed = threading.Event()

    class LocalOrigin(http.server.BaseHTTPRequestHandler):
        def do_PROPFIND(self):
            self.send_response(207)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def do_GET(self):
            if self.path == "/failed":
                # A dropped connection before the response headers.
                self.close_connection = True
                return
            if self.path == "/cut-stream":
                # Once headers have been sent the stream can fail with a 200.
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Content-Length", "128")
                self.end_headers()
                self.wfile.write(b"data: partial\n\n")
                self.close_connection = True
                return
            if self.path != "/graphql/slow":
                self.send_error(404)
                return
            if pending.is_set():
                replayed.set()
            else:
                pending.set()
                if not release.wait(timeout=15):
                    self.send_error(504)
                    return
            self.send_response(200)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def log_message(self, *_):
            pass

    with http.server.HTTPServer(("127.0.0.1", 0), LocalOrigin) as origin:
        base = f"http://127.0.0.1:{origin.server_port}"

        def request(method, url, expected):
            with contextlib.closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
                client.request(method, url)
                response = client.getresponse()
                response.read()
                assert response.status == expected, response.status
            send("frame 5")

        threading.Thread(target=origin.serve_forever, daemon=True).start()
        try:
            request("PROPFIND", base + "/first", 207)
            request("GET", base + "/missing", 404)
            count(2, 2)
            choose("proto", "HTTP/1.1")
            choose("method", "PROPFIND")
            choose("host", "127.0.0.1")
            choose("status", "207")
            count(1, 2)
            request("GET", base + "/excluded", 404)
            count(1, 3)
            request("PROPFIND", base + "/second", 207)
            count(2, 4)
            assert selected() == ["PROPFIND 127.0.0.1/first · 207 · HTTP/1.1"]
            send("key cmd-f")
            send("type path:/second")
            count(1, 4)
            assert selected() == ["PROPFIND 127.0.0.1/second · 207 · HTTP/1.1"]
            click("clear-search")
            count(2, 4)
            click("filter-clear-all")
            count(4, 4)
            print("PASS: dynamic method, exact status and live filtered capture on loopback")

            # Keep the origin waiting while the dialog opens. On completion
            # the selected request changes from HTTP/1.1 to GraphQL and
            # disappears from the list. Only the original URL should replay.
            choose("proto", "HTTP/1.1")
            choose("status", "Pending")
            count(0, 4)
            with contextlib.closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
                client.request("GET", base + "/graphql/slow")
                assert pending.wait(timeout=5), "Origin never received the pending request"
                send("frame 5")
                count(1, 5)
                choose("status", "207")
                count(3, 5)
                assert selected() == ["GET 127.0.0.1/graphql/slow · Pending · HTTP/1.1"]
                click("inspect-repeat-adv")
                send('click label:"Iterations (1–500)"')
                send("key cmd-a")
                send("type 1")
                release.set()
                response = client.getresponse()
                response.read()
                assert response.status == 200
            send("frame 5")
            count(2, 5)
            assert selected()[0].startswith("PROPFIND ")
            click("repeat-start")
            assert replayed.wait(timeout=5), "Repeat Advanced lost the original request"
            send("frame 5")
            click("repeat-close")
            click("filter-clear-all")
            count(6, 6)
            print("PASS: pending status, live protocol change and original replay target")

            request("GET", base + "/failed", 502)
            choose("status", "Failed")
            count(1, 7)
            assert selected() == ["GET 127.0.0.1/failed · 502 · Failed · HTTP/1.1"]
            with contextlib.suppress(http.client.IncompleteRead, http.client.RemoteDisconnected):
                request("GET", base + "/cut-stream", 200)
            send("frame 5")
            count(2, 8)
            choose("proto", "SSE")
            count(1, 8)
            assert selected() == ["GET 127.0.0.1/cut-stream · 200 · Failed · SSE"]
            send("key cmd-f")
            send("type status:2xx status:failed")
            count(1, 8)
            print("PASS: failed connection and interrupted 200 stream retain their status codes")
        finally:
            release.set()
            origin.shutdown()


def exercise_restore(binary):
    """A new proxy listener used to overwrite the first restored request."""
    stamp = "2026-01-01T00:00:00Z"
    body = {"bytes": "", "total_len": 0, "truncated": False}
    exchanges = [
        dict(id=i, uuid=f"10000000-0000-4000-8000-{i:012d}", started_at=stamp,
             method="GET", scheme="https", host=f"saved-{i:03d}.test", port=443,
             client_app=f"Client-{i:03d}",
             path="/saved", protocol="http2", decrypted=True, status=200,
             request_headers=[], response_headers=[], request_body=body,
             response_body=body, timing={}, mutations=[], completed=True)
        for i in range(1, 101)
    ]
    archive = dict(format="jetman-session", version=1, saved_at=stamp, exchanges=exchanges)
    with launch(binary, archive) as (send, port):
        def count(shown, total):
            label = send("find id:traffic-count")["elements"][0]["label"]
            assert label == f"{shown} / {total} reqs", label

        def scroll_to_last(first_id, last_id):
            # Offscreen rows should be created only when scrolled into view.
            assert send(f"find id:{last_id}")["count"] == 0
            first = send(f"find id:{first_id}")["elements"][0]["bounds"]
            send(f"scroll {int(first['x'] + 10)} {int(first['y'] + 10)} 0 -3500")
            send("frame 3")
            assert send(f"find id:{last_id}")["count"] == 1

        count(100, 100)
        scroll_to_last("host-sel-saved-001.test", "host-sel-saved-100.test")
        send("click id:host-sel-saved-100.test")
        send("click id:host-sel-saved-099.test mods=shift")
        count(2, 100)
        send("click id:tmode-Apps")
        scroll_to_last("app-sel-Client-001", "app-sel-Client-100")
        send("click id:app-sel-Client-100")
        count(1, 100)
        send("click id:tmode-Domains")
        assert send("find id:host-sel-saved-099.test")["elements"][0]["selected"]
        send("click id:filter-clear-all")
        count(100, 100)
        print("PASS: virtual domain and app trees, independent scrolling and combined selection")

        send("click id:trigger-filter.host")
        scroll_to_last("filter-option-saved-001.test", "filter-option-saved-100.test")
        send("click id:filter-option-saved-100.test")
        send('click label:"Search hosts"')
        send("type SAVED-001")
        send("click id:filter-option-saved-001.test")
        send("key escape")
        count(2, 100)
        # Only contact a loopback origin; saved hostnames are never resolved.
        with socket.socket() as origin:
            origin.bind(("127.0.0.1", 0))
            origin.listen()
            origin.settimeout(5)
            with contextlib.closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
                client.request("GET", f"http://127.0.0.1:{origin.getsockname()[1]}/live")
                conn, _ = origin.accept()
                with conn:
                    conn.settimeout(5)
                    conn.recv(4096)
                    conn.sendall(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                assert client.getresponse().status == 204
        send("frame 5")
        count(2, 101)
        send("click id:trigger-filter.host")
        send("click id:clear-facet")
        send("key escape")
        count(101, 101)
        print("PASS: virtual host list, search and live capture alongside a restored session")


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        sys.exit("Run on macOS with Python assertions enabled.")
    root = Path(__file__).resolve().parent.parent
    binary = root / "target/debug/jetman"
    exercise_pending_recovery(binary)
    exercise_start(binary)
    with launch(binary) as driver:
        exercise(*driver)
    exercise_restore(binary)
