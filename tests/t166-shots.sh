#!/usr/bin/env bash
# The ui skill's shots.js captures one shot set for the design pair: each
# state at 390 and 1280 px as a first-paint and a settled shot, a state that
# a click opens, and one move between two screens shot 100 ms after the click
# and settled, with whether the move kept the header element. A page visit
# that redraws everything is what reads as reloading, so a move that loads a
# new document must say the header was not kept.
#
# Needs python3 and playwright-cli (without it the test skips).

real_cache=${XDG_CACHE_HOME:-$HOME/.cache}
caller_home=$HOME
caller_config=${XDG_CONFIG_HOME:-$HOME/.config}
short_tmp=${XDG_RUNTIME_DIR:-/tmp}
lock=$short_tmp/hub-browser.lock
source "$(dirname -- "$0")/lib.sh"
t_init

if ! command -v playwright-cli >/dev/null 2>&1; then
	printf 'ok 1 # skip playwright-cli is not installed\n'
	_checks=1
	exit 0
fi

server=
stop_all() {
	local status=$?
	[ -n "$server" ] && kill "$server" 2>/dev/null && wait "$server" 2>/dev/null
	(exit "$status")
	t_done
}
trap stop_all EXIT

# Two screens of one page: Next moves in the page and keeps the header,
# Reload loads a new document. More opens a line, the state a click makes.
site=$T_TMP/site
mkdir -p "$site"
cat >"$site/index.html" <<'EOF'
<!doctype html>
<meta charset="utf-8">
<title>Shots</title>
<header><b>Shop</b> <a id="next" href="/next">Next</a> <a id="reload" href="/other.html">Reload</a></header>
<main><h1 id="title">List</h1><button id="more">More</button><p id="line" hidden>An opened line</p></main>
<script>
  document.getElementById("next").addEventListener("click", (event) => {
    event.preventDefault()
    history.pushState(null, "", "/next")
    document.getElementById("title").textContent = "Next"
  })
  document.getElementById("more").addEventListener("click", () => {
    document.getElementById("line").hidden = false
  })
</script>
EOF
cp "$site/index.html" "$site/other.html"
# The loaded state's page holds an image the server sends 1.5 s late, so its
# load ends well after its first paint.
sed 's|<main>|<main><img src="/slow.png" alt="" width="1" height="1">|' "$site/index.html" >"$site/slow.html"
cat >"$T_TMP/serve.py" <<'EOF'
import http.server, sys, time
class Slow(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/slow.png":
            time.sleep(1.5)
            self.send_response(404)
            self.end_headers()
            return
        super().do_GET()
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), lambda *a: Slow(*a, directory=sys.argv[2])).serve_forever()
EOF
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
python3 "$T_TMP/serve.py" "$port" "$site" >"$T_TMP/site.log" 2>&1 &
server=$!
for _ in $(seq 50); do
	curl -sf "http://127.0.0.1:$port/" >/dev/null && break
	sleep 0.1
done

pw() { HOME=$caller_home XDG_CONFIG_HOME=$caller_config XDG_CACHE_HOME=$real_cache TMPDIR=$short_tmp playwright-cli -s="shots-$$" "$@"; }
shopt -u patsub_replacement 2>/dev/null
js=$(<"$WF_ROOT/skills/ui/shots.js")
shoot() { # <out> <move click>
	mkdir -p "$1"
	local job='{"base":"http://127.0.0.1:'$port'","out":"'$1'","states":[{"screen":"list","state":"loaded","path":"/slow.html"},{"screen":"list","state":"open","path":"/","click":"#more"}],"move":{"name":"list-to-next","from":"/","click":"'$2'","keep":"header"}}'
	printf '%s\n' "${js//const job = JOB;/const job = $job;}" >"$1.js"
	pw run-code --filename "$1.js" 2>&1 | sed -n '/^### Result/{n;p;}' >"$1/metrics.json"
}

exec 9>"$lock"
flock 9
pw open about:blank >/dev/null 2>&1
shoot "$T_TMP/set" "#next"
shoot "$T_TMP/reload" "#reload"
pw close >/dev/null 2>&1
exec 9>&-

shots=$(cd "$T_TMP/set" && ls ./*.png 2>/dev/null | sed 's|^\./||' | sort | tr '\n' ' ')
is "$(cd "$T_TMP/set" && ls ./*.png 2>/dev/null | wc -l | tr -d ' ')" 12 "two states and a move make 12 shots"
for width in 390 1280; do
	for state in loaded open; do
		like "$shots" "list-$state-$width-first.png list-$state-$width-settled.png" "the $state state has a first and a settled shot at $width"
	done
	like "$shots" "move-list-to-next-$width-100ms.png move-list-to-next-$width-settled.png" \
		"the move has a 100 ms and a settled shot at $width"
done

metric() { python3 -c 'import json,sys; m=json.load(open(sys.argv[1])); print(eval(sys.argv[2]))' "$1/metrics.json" "$2" 2>&1; }
for width in 390 1280; do
	is "$(metric "$T_TMP/set" "type(m['list-loaded']['$width']['layoutShift']) in (int, float)")" True \
		"metrics.json holds the layout shift at $width"
	is "$(metric "$T_TMP/set" "m['list-loaded']['$width']['loadMs'] > 0")" True "metrics.json holds the load time at $width"
	is "$(metric "$T_TMP/set" "0 < m['list-loaded']['$width']['firstShotMs'] < m['list-loaded']['$width']['loadMs']")" True \
		"the first shot is taken at the first paint, before the load ends, at $width"
	is "$(metric "$T_TMP/set" "m['move-list-to-next']['$width']['kept']")" True "a move in the page keeps the header at $width"
	is "$(metric "$T_TMP/reload" "m['move-list-to-next']['$width']['kept']")" False \
		"a move that loads a new document does not keep the header at $width"
done
