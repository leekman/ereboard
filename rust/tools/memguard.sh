#!/bin/bash
# Garde-fou mémoire pour les sessions d'agents : tue tout process de l'utilisateur
# dont la mémoire résidente dépasse LIMIT_GB, et le note dans LOG.
# Usage : rust/tools/memguard.sh [LIMIT_GB]   (Ctrl-C pour arrêter)
LIMIT_GB=${1:-6}
LOG=${MEMGUARD_LOG:-$HOME/.cache/ereboard-memguard.log}
mkdir -p "$(dirname "$LOG")"
LIMIT_KB=$((LIMIT_GB * 1024 * 1024))
# Never kill these even if large.
SPARE='WindowServer|kernel_task|Finder|Dock|loginwindow|OrbStack|Docker|zen|Zen|Google Chrome|Safari|Slack|Warp|stable|claude'
echo "$(date '+%F %T') memguard démarré (limite ${LIMIT_GB} Go, pid $$)" >> "$LOG"
while true; do
  ps -U "$(id -u)" -o pid=,rss=,comm= | while read -r pid rss comm; do
    if [ "$rss" -gt "$LIMIT_KB" ] && ! echo "$comm" | grep -Eq "$SPARE"; then
      args=$(ps -o args= -p "$pid" 2>/dev/null | cut -c1-300)
      kill -9 "$pid" 2>/dev/null && echo "$(date '+%F %T') TUÉ pid=$pid rss=$((rss/1024)) Mo $comm :: $args" >> "$LOG"
    fi
  done
  sleep 2
done
