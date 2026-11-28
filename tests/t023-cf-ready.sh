#!/usr/bin/env bash
# t_cf_dev's port is free when it is picked, then released for cf dev to
# bind, so another process can take it first. t152 (and t162 before it, idea
# F7VXPH7G) went red that way during a playwright walk: the readiness curl got
# an answer from the other process, and the store's socket then could not
# connect. Ready means cf dev itself says it listens on that port.
source "$(dirname -- "$0")/lib.sh"
t_init

# A cf whose first start finds its port taken by another server, which answers
# at once, and says so only a moment later, as cf dev does; the next start
# binds its port and says it is ready, as cf dev does.
fake=$T_TMP/fakeweb
mkdir -p "$fake/node_modules/.bin" "$T_TMP/app"
cat >"$fake/node_modules/.bin/cf" <<EOF
#!/usr/bin/env bash
if [ ! -e "$T_TMP/taken" ]; then
	touch "$T_TMP/taken"
	python3 -m http.server "\$3" --bind 127.0.0.1 >/dev/null 2>&1 &
	sleep 2
	echo "Error: Address already in use (127.0.0.1:\$3)"
	exit 1
fi
echo "\$3" >"$T_TMP/ours"
python3 -m http.server "\$3" --bind 127.0.0.1 >/dev/null 2>&1 &
sleep 1
echo "[wrangler:info] Ready on http://localhost:\$3"
wait
EOF
chmod +x "$fake/node_modules/.bin/cf"
export HUBWEB=$fake real_cache=$XDG_CACHE_HOME WF_CF_SLOTS=$T_TMP/slots

t_cf_dev "$T_TMP/app" "$T_TMP/cf.log"
up=$?
is "$up" 0 "cf dev comes up on a second port"
is "$CF_DEV_PORT" "$(cat "$T_TMP/ours" 2>/dev/null)" "the port it reports is the one cf dev says it listens on"
kill -TERM -- "-$CF_DEV_PID" 2>/dev/null
