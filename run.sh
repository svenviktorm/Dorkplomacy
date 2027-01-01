#!/usr/bin/env bash
# Toggle the Dorkplomacy server (with the Discord bot) in the background.
#
#   ./run.sh          start it if it's off, stop it if it's on
#   ./run.sh status   say whether it's running
#
# Settings come from .env (see .env.example), including the Discord bot's
# token; a value already set in the environment wins over .env.
# DORK_ADDR defaults to 127.0.0.1:3000, behind an HTTPS reverse proxy such
# as Caddy (see the README). Output goes to server.log.
#
# sudo is used only when it's needed: to listen on a port below 1024, or to
# stop a server that was started as root.
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")"

PIDFILE="server.pid"
LOGFILE="server.log"
BIN="target/release/dorkplomacy"

SUDO=""

running_pid() {
    [[ -f $PIDFILE ]] || return 1
    local pid
    pid=$(<"$PIDFILE")
    # ps works on root-owned processes too (kill -0 wouldn't without sudo).
    if [[ -n $pid ]] && ps -p "$pid" -o comm= 2>/dev/null | grep -q dorkplomacy; then
        echo "$pid"
        return 0
    fi
    return 1
}

if [[ ${1:-} == status ]]; then
    if pid=$(running_pid); then echo "running (pid $pid)"; else echo "stopped"; fi
    exit 0
fi

if pid=$(running_pid); then
    echo "Stopping Dorkplomacy (pid $pid)..."
    # A server started as root (on port 80, say) needs sudo to stop.
    if [[ $EUID -ne 0 && $(ps -p "$pid" -o uid= | tr -d ' ') != "$EUID" ]]; then
        SUDO="sudo"
    fi
    # SIGINT triggers the server's graceful shutdown (same as Ctrl-C).
    $SUDO kill -INT "$pid"
    for _ in {1..50}; do
        ps -p "$pid" >/dev/null 2>&1 || break
        sleep 0.1
    done
    if ps -p "$pid" >/dev/null 2>&1; then
        echo "Still running, forcing it."
        $SUDO kill -KILL "$pid"
    fi
    $SUDO rm -f "$PIDFILE"
    echo "Stopped."
    exit 0
fi

OWNER="${SUDO_USER:-$USER}"

if [[ ! -f .env ]]; then
    cp .env.example .env
    chmod 600 .env
    [[ $EUID -eq 0 ]] && chown "$OWNER": .env
    echo "Made .env from .env.example: put your Discord bot's token in it (or leave it empty for no bot)."
fi

# Read .env (NAME=value, quotes optional), skipping empty values so the
# defaults apply, and not overriding what the environment already sets.
while IFS='=' read -r name value; do
    name=${name//[[:space:]]/}
    value=${value%$'\r'}
    value=${value#[\"\']}
    value=${value%[\"\']}
    if [[ $name =~ ^[A-Z_][A-Z0-9_]*$ && -n $value && -z ${!name:-} ]]; then
        export "$name=$value"
    fi
done < <(grep -v '^[[:space:]]*#' .env)
export DORK_ADDR="${DORK_ADDR:-127.0.0.1:3000}"

# Ports below 1024 need root.
port=${DORK_ADDR##*:}
if [[ $EUID -ne 0 && $port =~ ^[0-9]+$ && $port -lt 1024 ]]; then
    SUDO="sudo"
fi
# A server once started as root leaves its log and pid file owned by root.
if [[ -z $SUDO && $EUID -ne 0 ]]; then
    for f in "$LOGFILE" "$PIDFILE"; do
        if [[ -e $f && ! -O $f ]]; then
            echo "Taking back $f (left owned by root by an earlier run)..."
            sudo chown "$OWNER": "$f"
        fi
    done
fi

# Build as the normal user so target/ doesn't end up owned by root.
# Earlier `sudo cargo ...` runs may have left root-owned files behind; hand them back.
if [[ -d target ]] && [[ -n $(find target -not -user "$OWNER" -print -quit) ]]; then
    echo "Fixing ownership of target/ (left behind by an earlier sudo build)..."
    if [[ $EUID -eq 0 ]]; then chown -R "$OWNER": target; else sudo chown -R "$OWNER": target; fi
fi

echo "Building..."
if [[ $EUID -eq 0 && -n ${SUDO_USER:-} ]]; then
    sudo -u "$SUDO_USER" -H cargo build --release
else
    cargo build --release
fi

# sudo drops the environment, so hand every DORK_* setting over explicitly.
settings=()
while IFS= read -r name; do
    settings+=("$name=${!name}")
done < <(compgen -e | grep '^DORK_')

echo "Starting Dorkplomacy on $DORK_ADDR (log: $LOGFILE)..."
if [[ -z ${DORK_DISCORD_TOKEN:-} ]]; then
    echo "note: DORK_DISCORD_TOKEN is empty in .env, so the Discord bot won't run"
fi
$SUDO env "${settings[@]}" \
    bash -c 'nohup "$1" >>"$2" 2>&1 </dev/null & echo $! >"$3"' _ "$BIN" "$LOGFILE" "$PIDFILE"

sleep 1
if pid=$(running_pid); then
    echo "Running (pid $pid). Run ./run.sh again to stop it."
else
    echo "It didn't start; last lines of $LOGFILE:"
    tail -n 20 "$LOGFILE"
    exit 1
fi
