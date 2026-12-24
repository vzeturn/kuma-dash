"""Install test against the real Uptime Kuma: check.py <admin password> add|keep"""
import base64, json, sys, time, urllib.request

NAME = "B1-SR-IDF1-CORE-01"


def call(path, body=None):
    headers = {"Authorization": "Basic " + base64.b64encode(f"admin:{sys.argv[1]}".encode()).decode(),
               "Content-Type": "application/json", "X-Requested-With": "test"}
    data = json.dumps(body).encode() if body else None
    return json.load(urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:8080" + path, data, headers), timeout=60))


if sys.argv[2] == "add":
    device = {"name": NAME, "kind": "ping", "target": "127.0.0.1", "interval": 20, "retries": 0}
    assert call("/api/kuma", {"action": "save_devices", "devices": [device]}) == {"failed": []}
for _ in range(60):
    try:
        snapshot = call("/api/snapshot")
        if not snapshot["error"] and [d["name"] for d in snapshot["devices"] if d["status"] == 1] == [NAME]:
            print("Device is up")
            sys.exit()
    except OSError as e:
        print(e)
    time.sleep(2)
sys.exit(f"Not up: {call('/api/snapshot')}")
