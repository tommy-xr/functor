#!/bin/sh
# Try Frame.withWebPage on a worn, awake Quest: serve the probe page from this
# machine, start the runner, hover, tap, scroll and drag the page by an injected
# controller, and print what happened. Real controllers do nothing until it
# says "Now by hand": the injected one replaces them.
# Usage: quest.sh [url]     Ctrl-C ends it.
set -eu
app=${APP:-dev.functor.runner} port=${PORT:-8123}
cd "$(dirname "$0")"
api=http://127.0.0.1:8124
adb forward tcp:8124 "tcp:$port" >/dev/null
adb reverse tcp:8777 tcp:8777 >/dev/null
python3 -I -c '
import http.server
page = open("probe.html", "rb").read()
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/beat"):
            print(self.path, flush=True)
        self.send_response(200); self.send_header("content-type", "text/html"); self.end_headers()
        self.wfile.write(b"" if self.path.startswith("/beat") else page)
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(("127.0.0.1", 8777), H).serve_forever()' > /tmp/web-page-beats.log &
server=$!
trap 'kill $server; adb shell am force-stop $app; adb forward --remove tcp:8124; adb reverse --remove tcp:8777' EXIT
trap 'exit 0' INT TERM
since=$(adb shell date '+%m-%d_%H:%M:%S.000' | tr _ ' ')
adb shell am start -n "$app"/android.app.NativeActivity
ok=; for _ in $(seq 1 20); do curl -sf -m 3 "$api/state?model=0" >/dev/null && ok=1 && break; sleep 1; done
[ -n "$ok" ] || { echo "it didn't start: put the headset on and clear any boundary dialog"; adb logcat -d -T "$since" | grep "Launch is blocked" | tail -1; exit 1; }
python3 -I -c '
import json, sys
source = open("game.fun").read()
if len(sys.argv) > 1: source = source.replace("http://127.0.0.1:8777/", sys.argv[1])
print(json.dumps([["game.fun", source]]))' "$@" | curl -s -m 30 -X POST --data-binary @- "$api/load-project?name=web-page"; echo
sleep 10
# hand x y trigger stick: the right controller, square to the page.
hand() { curl -s -o /dev/null -X POST -d "{\"type\":\"xr\",\"right\":{\"active\":true,\"trigger\":$3,\"thumbstick\":[0,$4],\"aim\":{\"position\":[$1,$2,0.0],\"orientation\":[0,0,0,1]}}}" "$api/input"; }
hand -0.665 0.3 0.0 0; sleep 1                                  # hover the button
hand -0.665 0.3 1.0 0; sleep 0.2; hand -0.665 0.3 0.0 0; sleep 2 # tap it
curl -s -m 20 -X POST "$api/capture" -o /tmp/web-page.png -w "capture %{http_code}: /tmp/web-page.png\n"
hand 0.0 -0.1 0.0 -1; sleep 0.5; hand 0.0 -0.1 0.0 0; sleep 2   # the stick, down
hand 0.0 -0.2 1.0 0                                             # drag up
for y in -0.15 -0.1 -0.05 0.0 0.05 0.1; do hand 0.0 $y 1.0 0; sleep 0.03; done
hand 0.0 0.1 0.0 0; sleep 2
curl -s -X POST -d '{"type":"xr_clear"}' "$api/input"; echo
adb logcat -d -T "$since" -s functor | grep -E "web page|error|stages" | tail -12
cut -c1-90 /tmp/web-page-beats.log | uniq
echo "Now by hand: right trigger taps, a drag or the thumbstick scrolls; stick left or right zooms, B back, A forward, grip reloads. Ctrl-C to end."
wait $server
