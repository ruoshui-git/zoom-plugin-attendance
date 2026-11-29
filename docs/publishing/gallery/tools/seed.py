import json, sys, urllib.request
root, port = sys.argv[1], sys.argv[2]
base = f"http://127.0.0.1:{port}"
H = {"Content-Type": "application/json", "Origin": base}
def call(method, path, body=None):
    req = urllib.request.Request(base + path, data=json.dumps(body).encode() if body is not None else None, headers=H, method=method)
    with urllib.request.urlopen(req) as r:
        return r.read().decode()
cfg = json.load(open(root + "/config.json", encoding="utf-8"))
print(call("POST", "/api/config/example-data", cfg)[:200])
for iid, mode in json.load(open(root + "/states.json")).items():
    d = json.loads(call("GET", f"/api/meetings/{iid}/state"))
    v = dict(d.get("value") or {}); v["mode"] = mode
    call("PUT", f"/api/meetings/{iid}/state", {"revision": d.get("revision"), "value": v})
print("states set")
print(call("GET", "/api/zoom/status")[:300] if True else "")
