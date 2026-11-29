"""Smoke test for recap-mcp over stdio.

Builds a throwaway data dir from the Slovak/English fixtures (plus the generated notes in
tests/out/ when present), starts the server binary with RECAP_DATA_DIR pointing at it, and sends
initialize -> notifications/initialized -> tools/list -> tools/call for every tool.
transcribe_file is exercised twice: once with a fake "app" that accepts the inbox request,
once with nobody listening (queued).

    python crates/recap-mcp/tests/stdio_smoke.py [path/to/recap-mcp(.exe)]
"""
import json, os, pathlib, shutil, subprocess, sys, tempfile, threading, time

ROOT = pathlib.Path(__file__).resolve().parents[3]
EXE = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "target/debug" / ("afterword-mcp.exe" if os.name == "nt" else "afterword-mcp"))


def make_data_dir() -> pathlib.Path:
    d = pathlib.Path(tempfile.mkdtemp(prefix="recap-mcp-smoke-"))
    for mid, fx, out, created in [("2026-11-26-1000-a1b2", "notes-sk.json", "notes-sk.json", "2026-11-26T10:00:00Z"),
                                  ("2026-11-27-1500-c3d4", "notes-en.json", "notes-en.json", "2026-11-27T15:00:00Z")]:
        t = json.loads((ROOT / "tests/fixtures" / fx).read_text(encoding="utf-8"))
        notes_path = ROOT / "tests/out" / out
        m = {"id": mid, "createdAt": created, "source": {"kind": "file", "path": f"C:/rec/{mid}.m4a"}, "audioPath": "audio.m4a",
             "transcript": t, "chat": [], "status": "ready"}
        if notes_path.exists():
            m["notes"] = json.loads(notes_path.read_text(encoding="utf-8"))
        (d / "meetings" / mid).mkdir(parents=True)
        (d / "meetings" / mid / "meeting.json").write_text(json.dumps(m, ensure_ascii=False, indent=1), encoding="utf-8")
    (d / "call.m4a").write_bytes(b"not really audio")
    return d


class Client:
    def __init__(self, exe, env):
        self.p = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
        self.n = 0

    def send(self, method, params=None, notify=False):
        msg = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        if not notify:
            self.n += 1
            msg["id"] = self.n
        self.p.stdin.write((json.dumps(msg) + "\n").encode())
        self.p.stdin.flush()
        if notify:
            return None
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise SystemExit("server closed stdout; stderr:\n" + self.p.stderr.read().decode(errors="replace"))
            r = json.loads(line)
            if r.get("id") == self.n:
                return r

    def call(self, name, args):
        r = self.send("tools/call", {"name": name, "arguments": args})
        if "error" in r:
            return True, json.dumps(r["error"])
        res = r["result"]
        return res.get("isError", False), "".join(c.get("text", "") for c in res["content"])


def main():
    data = make_data_dir()
    env = dict(os.environ, AFTERWORD_DATA_DIR=str(data))
    c = Client(EXE, env)
    fails = []

    def check(label, cond, detail=""):
        print(("PASS " if cond else "FAIL ") + label + (f"  — {detail}" if detail and not cond else ""))
        if not cond:
            fails.append(label)

    init = c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "0"}})
    res = init.get("result", {})
    check("initialize", res.get("serverInfo", {}).get("name") == "afterword" and "tools" in res.get("capabilities", {}), json.dumps(init)[:300])
    print("     protocolVersion:", res.get("protocolVersion"), "| server:", res.get("serverInfo"))
    c.send("notifications/initialized", notify=True)

    tools = c.send("tools/list", {})["result"]["tools"]
    names = sorted(t["name"] for t in tools)
    check("tools/list", names == ["get_notes", "get_transcript", "list_meetings", "search_meetings", "transcribe_file"], str(names))
    for t in tools:
        print(f"     {t['name']}: required={t['inputSchema'].get('required', [])}")

    err, txt = c.call("list_meetings", {})
    rows = json.loads(txt) if not err else []
    check("list_meetings", len(rows) == 2 and rows[0]["id"] == "2026-11-27-1500-c3d4", txt[:300])
    print("     " + " | ".join(f"{r['id']} {r['title']!r} {r['duration']} {r['status']}" for r in rows))

    r = c.send("tools/call", {"name": "list_meetings"})  # no "arguments" at all
    check("list_meetings without arguments", "result" in r and not r["result"].get("isError"), json.dumps(r)[:300])

    err, txt = c.call("get_notes", {"id": "2026-11-26-1000-a1b2"})
    check("get_notes", not err and "## Úlohy" in txt, txt[:300])
    print("     " + "\n     ".join(txt.splitlines()[:4]))

    err, txt = c.call("get_transcript", {"id": "2026-11-26-1000-a1b2"})
    check("get_transcript (text)", not err and "] Martina Kováčová: " in txt, txt[:300])
    print("     " + "\n     ".join(txt.splitlines()[2:5]))
    err, txt = c.call("get_transcript", {"id": "2026-11-26-1000-a1b2", "format": "json"})
    check("get_transcript (json)", not err and json.loads(txt)["language"] == "sk", txt[:200])

    err, txt = c.call("search_meetings", {"query": "zalohova faktura"})
    hits = json.loads(txt) if not err else []
    check("search_meetings (accent-insensitive)", bool(hits) and hits[0]["id"] == "2026-11-26-1000-a1b2", txt[:300])
    if hits:
        print("     " + hits[0]["matches"][0][:120])
    err, txt = c.call("search_meetings", {"query": "Trakline API"})
    check("search_meetings (en)", "2026-11-27-1500-c3d4" in txt, txt[:200])

    err, txt = c.call("get_notes", {"id": "../../etc"})
    check("get_notes rejects bad id (isError)", err and "invalid meeting id" in txt, txt)

    # fake app: accept the first inbox request like src-tauri/src/inbox.rs does
    def fake_app():
        inbox = data / "inbox"
        for _ in range(40):
            if inbox.exists():
                for f in inbox.iterdir():
                    n = f.name
                    if n.endswith(".json") and not n.endswith((".accepted.json", ".rejected.json")):
                        req = json.loads(f.read_text(encoding="utf-8"))
                        (inbox / n.replace(".json", ".accepted.json")).write_text(json.dumps({"path": req["path"], "meetingId": req["meetingId"]}))
                        f.unlink()
                        return
            time.sleep(0.2)
    th = threading.Thread(target=fake_app)
    th.start()
    err, txt = c.call("transcribe_file", {"path": str(data / "call.m4a"), "language": "sk"})
    th.join()
    check("transcribe_file (app accepts)", not err and json.loads(txt)["status"] == "accepted", txt)
    print("     " + txt.replace("\n", " ")[:200])

    t0 = time.time()
    err, txt = c.call("transcribe_file", {"path": str(data / "call.m4a")})
    check("transcribe_file (no app -> queued)", not err and json.loads(txt)["status"] == "queued", txt)
    print(f"     queued after {time.time() - t0:.1f}s; request files:", sorted(p.name for p in (data / "inbox").iterdir()))
    err, txt = c.call("transcribe_file", {"path": str(data / "nope.txt")})
    check("transcribe_file rejects missing file", err and "not found" in txt, txt)

    c.p.stdin.close()
    c.p.wait(timeout=10)
    print("stderr:", c.p.stderr.read().decode(errors="replace").strip())
    shutil.rmtree(data, ignore_errors=True)
    print(f"\n{'ALL PASSED' if not fails else 'FAILED: ' + ', '.join(fails)}")
    sys.exit(1 if fails else 0)


if __name__ == "__main__":
    main()
