#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# bootstrap_ubuntu.sh: what setup.sh and run.sh need on a clean Ubuntu 26.04 (x86_64) and do not
# install themselves: a JDK 21, Maven, PostgreSQL 17, the mysql client, Node.js with npm (LASSO's
# PGlite), rustup, and a MySQL 8.4 server in Docker for the sets MySQL judges. Needs sudo and Docker.
# Then: setup.sh.
#
#   sh bootstrap_ubuntu.sh                       # MYSQL_CPUS=0,1 keeps the server on those CPUs
#
# It prints the lines for config.local.sh. The MySQL root password is made here and kept in
# ~/.config/sqleq-bench/mysql-root-pw, readable by you alone; it is not printed.
set -eu
MYSQL_IMAGE=${MYSQL_IMAGE:-mysql:8.4}
MYSQL_NAME=${MYSQL_NAME:-sqleq-mysql84}
MYSQL_PORT=${MYSQL_PORT:-3306}

# apt must not start a PostgreSQL server of its own: the harness starts private ones
sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends postgresql-common
sudo mkdir -p /etc/postgresql-common/createcluster.d
echo 'create_main_cluster = false' | sudo tee /etc/postgresql-common/createcluster.d/no-main.conf > /dev/null
sudo apt-get install -y -qq --no-install-recommends openjdk-21-jdk-headless maven postgresql-17 mysql-client sqlite3 \
  nodejs npm

# Rust: setup.sh adds the nightly QED is pinned to
[ -x "$HOME/.cargo/bin/cargo" ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal

# MySQL 8.4, reachable from this machine only
PWF=$HOME/.config/sqleq-bench/mysql-root-pw
mkdir -p "$(dirname "$PWF")"
[ -s "$PWF" ] || ( umask 077; tr -dc 'A-Za-z0-9' < /dev/urandom | head -c 24 > "$PWF" )
chmod 600 "$PWF"
if ! docker ps -a --format '{{.Names}}' | grep -qx "$MYSQL_NAME"; then
  # shellcheck disable=SC2086
  docker run -d --name "$MYSQL_NAME" --restart unless-stopped ${MYSQL_CPUS:+--cpuset-cpus $MYSQL_CPUS} \
    -v "$PWF":/run/secrets/mysql-root-pw:ro -e MYSQL_ROOT_PASSWORD_FILE=/run/secrets/mysql-root-pw \
    -p "127.0.0.1:$MYSQL_PORT:3306" "$MYSQL_IMAGE" > /dev/null
fi
i=0
until MYSQL_PWD=$(cat "$PWF") mysql -h 127.0.0.1 -P "$MYSQL_PORT" -uroot -N -e 'select 1' > /dev/null 2>&1; do
  i=$((i + 1)); [ "$i" -le 90 ] || { echo "bootstrap_ubuntu.sh: MySQL did not come up" >&2; exit 1; }
  sleep 2
done
echo "MySQL $(MYSQL_PWD=$(cat "$PWF") mysql -h 127.0.0.1 -P "$MYSQL_PORT" -uroot -N -e 'select version()') is up."
cat <<EOT

Put this in config.local.sh, beside config.sh (it is not committed):

PATH=\$HOME/.cargo/bin:\$PATH; export PATH
JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64; export JAVA_HOME
QED_JAVA_HOME=\$JAVA_HOME
SQLEQ_PG_BIN=/usr/lib/postgresql/17/bin; export SQLEQ_PG_BIN
PG_BIN=\$SQLEQ_PG_BIN
SQLEQ_MYSQL_URL=\${SQLEQ_MYSQL_URL:-mysql://root:\$(cat $PWF)@127.0.0.1:$MYSQL_PORT}
EOT
