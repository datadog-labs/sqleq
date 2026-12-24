# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What the drivers of tools that run their queries on a database engine share: the engines of
a slot.

    pg = engines.Postgres(databases=["w0"])     a PostgreSQL of the slot's own: a cluster under
                                                $TMPDIR from $PG_BIN, on a unix socket, stopped
                                                and removed when the driver ends
    my = engines.Mysql()                        the MySQL server of $SQLEQ_MYSQL_URL, which every
                                                slot shares: a scratch database there has the
                                                slot's name in its own (`tag()`), so that what a
                                                killed pair leaves can be found and dropped
    engines.respelled(insert, names)            an INSERT such a tool wrote, in the names of the
                                                pair's case file (case_names.py)

$SQLEQ_MYSQL_URL holds a password. It is read from the environment inside a process, never put on
a command line, and `masked` takes it out of whatever a tool printed before that reaches a row or
a log. `Mysql` needs PyMySQL, which a tool that runs on MySQL has in its own interpreter.

Python's standard library and PyMySQL, no newer than Python 3.8.
"""
import atexit
import hashlib
import os
import re
import shutil
import subprocess
import tempfile
import urllib.parse

import case_names   # beside this file: a driver has this directory on sys.path when it imports this


def tag():
    """The slot's name as part of a database's name: at most 20 characters (MySQL's names have 64, and a tool's own
    part of a scratch database's name takes up to 41 of them)."""
    name = re.sub(r"\W", "_", os.environ.get("SUITE_SLOT") or "p%d" % os.getpid())
    return name if len(name) <= 20 else "%s_%s" % (name[:11], hashlib.sha1(name.encode()).hexdigest()[:8])


def first(text, width=300):
    text = str(text).strip()
    return text.splitlines()[0][:width] if text else ""


# ---- PostgreSQL


class Postgres:
    """A cluster of the slot's own, as bench/compare's PostgreSQL engine starts one: UTF8 in
    the C locale, nothing synced to disk, reachable through `self.sock` only."""

    def __init__(self, databases=(), options="", connections=40):
        self.bin = os.environ["PG_BIN"]
        self.tmp = tempfile.mkdtemp(prefix="pg-")
        self.data, self.sock = os.path.join(self.tmp, "data"), os.path.join(self.tmp, "s")
        os.mkdir(self.sock)
        self.up = False
        try:
            self._run(["initdb", "-D", self.data, "-U", "postgres", "--no-sync", "-E", "UTF8", "--locale=C"])
            self._run(["pg_ctl", "-D", self.data, "-w", "-l", os.path.join(self.tmp, "log"), "-o",
                       "-k %s -c listen_addresses='' -c fsync=off -c max_connections=%d %s" % (self.sock, connections, options),
                       "start"])
        except Exception:
            shutil.rmtree(self.tmp, ignore_errors=True)
            raise
        self.up = True
        atexit.register(self.stop)
        for name in databases:
            self.psql("CREATE DATABASE " + name, check=True)

    def _run(self, cmd):
        p = subprocess.run([os.path.join(self.bin, cmd[0])] + cmd[1:], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, universal_newlines=True)
        if p.returncode != 0:
            raise RuntimeError("%s: exit %d: %s" % (cmd[0], p.returncode, first(p.stderr or p.stdout)))
        return p.stdout

    def psql(self, sql, database="postgres", check=False):
        """The lines `sql` gives; [] where the server refuses it, unless `check`."""
        try:
            return self._run(["psql", "-h", self.sock, "-U", "postgres", "-X", "-q", "-At", "-v", "ON_ERROR_STOP=1",
                              "-d", database, "-c", sql]).split("\n")[:-1]
        except RuntimeError:
            if check:
                raise
            return []

    def url(self, database="postgres", scheme="postgresql", **more):
        """A URL of a database here, as libpq and SQLAlchemy read one."""
        query = urllib.parse.urlencode(dict(host=self.sock, **more), safe="/")
        return "%s://postgres@/%s?%s" % (scheme, database, query)

    def recreate(self, database):
        """The database new: what a killed pair left in it is gone, with what it still ran."""
        self.psql("DROP DATABASE IF EXISTS %s WITH (FORCE)" % database)
        self.psql("CREATE DATABASE " + database)

    def end(self, application):
        """End the connections that carry the name `application`: a killed pair's statement and its transaction."""
        self.psql("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = '%s'" % application)

    def stop(self):
        if self.up:
            self.up = False
            subprocess.run([os.path.join(self.bin, "pg_ctl"), "-D", self.data, "-m", "immediate", "stop"],
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        shutil.rmtree(self.tmp, ignore_errors=True)


# ---- MySQL


def mysql_server():
    """How to reach the server, from $SQLEQ_MYSQL_URL."""
    s = urllib.parse.urlsplit(os.environ["SQLEQ_MYSQL_URL"])
    return {"host": s.hostname, "port": s.port or 3306, "user": urllib.parse.unquote(s.username or "root"),
            "password": urllib.parse.unquote(s.password or "")}


def mysql_url(scheme, database):
    """A URL of `database` on the server, for the environment of a process: it holds the password."""
    k = mysql_server()
    return "%s://%s:%s@%s:%d/%s" % (scheme, urllib.parse.quote(k["user"], safe=""), urllib.parse.quote(k["password"], safe=""),
                                    k["host"], k["port"], database)


def masked(text):
    """`text` without the server's password, in either spelling a URL has it."""
    if not os.environ.get("SQLEQ_MYSQL_URL"):
        return text
    secret = mysql_server()["password"]
    for s in sorted({secret, urllib.parse.quote(secret, safe="")}, key=len, reverse=True):
        if s:
            text = text.replace(s, "***")
    return text


class Mysql:
    """The shared server, for making and dropping a slot's scratch databases."""

    def __init__(self):
        import pymysql
        self.pymysql = pymysql
        self.c = pymysql.connect(autocommit=True, connect_timeout=25, **mysql_server())

    def _cursor(self):
        self.c.ping(reconnect=True)   # a step can be hours between two uses
        return self.c.cursor()

    def databases(self, prefix):
        """The databases whose name starts with `prefix`."""
        like = prefix.replace("\\", "\\\\").replace("_", "\\_").replace("%", "\\%") + "%"
        with self._cursor() as cur:
            cur.execute("SELECT schema_name FROM information_schema.schemata WHERE schema_name LIKE %s", (like,))
            return [r[0] for r in cur.fetchall()]

    def drop(self, names):
        """Drop each database; what still runs in it (a killed pair's statement, which may hold it) is ended first."""
        with self._cursor() as cur:
            for name in names:
                cur.execute("SELECT id FROM information_schema.processlist WHERE db = %s AND id <> CONNECTION_ID()", (name,))
                for (pid,) in cur.fetchall():
                    try:
                        cur.execute("KILL %d" % int(pid))
                    except self.pymysql.MySQLError:
                        pass
                cur.execute("DROP DATABASE IF EXISTS `%s`" % name.replace("`", "``"))
        return names

    def create(self, name):
        with self._cursor() as cur:
            cur.execute("CREATE DATABASE `%s`" % name.replace("`", "``"))

    def close(self):
        try:
            self.c.close()
        except Exception:
            pass


# ---- a tool's INSERT in the names of the case file


INSERT = re.compile(r"(?is)\s*INSERT\s+INTO\s+((?:%s)(?:\s*\.\s*(?:%s))*)\s*\(((?:\s*(?:%s)\s*,?)*)\)\s*(VALUES\b.*?)\s*;?\s*$"
                    % ((case_names.NAME,) * 3))


def respelled(statement, names):
    """An INSERT of a tool's, `INSERT INTO t (a, b) VALUES …`, with its table and columns as the
    case file writes them (`names`: case_names.Names). A qualifier before the table (ParSEval's
    "public".) goes: a case file has none. What stands after VALUES is the tool's, as it is, and
    is not read. `case_names.Unknown` for a statement of another form, or a name the case file
    does not have."""
    m = INSERT.match(statement)
    if not m:
        raise case_names.Unknown("a statement that is not `INSERT INTO t (…) VALUES …`")
    table, columns, rest = m.groups()
    cols = re.findall(case_names.NAME, columns)
    head = names.insert(table, cols, ["?"] * len(cols))   # INSERT INTO t (a, b) VALUES (?, ?)
    return head[:head.rindex(" VALUES (")] + " " + rest
