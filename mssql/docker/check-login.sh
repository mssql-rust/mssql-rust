#!/bin/sh
# Run inside the test container after the readiness message. A fresh
# server can still refuse the test login while it finishes setup.
set -eu
for client in /opt/mssql-tools18/bin/sqlcmd /opt/mssql-tools/bin/sqlcmd; do
    if [ -x "$client" ]; then
        export SQLCMDPASSWORD="${MSSQL_SA_PASSWORD:-$SA_PASSWORD}"
        exec "$client" -S tcp:127.0.0.1,1433 -U sa -C -b -l 3 -t 5 -Q "SELECT 1" >/dev/null
    fi
done
# Images without the tools retain the log check alone.
exit 0
