# SQL Server 2025 from Microsoft's container registry, pinned to a
# cumulative update (spec/sql-server-2025-testing SS25-1, SS25-2). CU11 is
# the first with the `json` and `vector` types. x86_64 only: on Apple
# silicon run it under Rosetta, not QEMU (SS25-7).
FROM mcr.microsoft.com/mssql/server:2025-CU11-ubuntu-24.04

USER root
COPY certs/server.* /certs/
RUN chmod 444 /certs/server.*
COPY certs/customCA.* /certs/
RUN chmod 444 /certs/customCA.*
COPY docker-mssql-2025.conf /var/opt/mssql/mssql.conf
RUN chown mssql /var/opt/mssql/mssql.conf
USER mssql
