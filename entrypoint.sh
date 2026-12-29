#!/bin/sh
set -eu
umask 077
case "${1:-serve}" in
  login) exec /app/garmin-dashboard login ;;
  serve) exec /app/garmin-dashboard ;;
  *) echo "Use serve or login" >&2; exit 2 ;;
esac
