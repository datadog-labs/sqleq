-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: an INSERT that leaves out a column a sequence numbers is compared by its rows in
--   order, which only a VALUES list or a source of one row states; a query's rows come in the
--   order the database reads them in, and the ORDER BY it ends in is not part of the bag it is
--   compared as (docs/SOUNDNESS.md)
-- witness: t = {}, u = {(1), (2)}, the sequence fresh: A adds (1, 1) and (2, 2), B adds (1, 2)
--   and (2, 1)
create table "t" ("id" SERIAL, "a" INTEGER);
create table "u" ("a" INTEGER);
INSERT INTO t (a) SELECT a FROM u ORDER BY a;
INSERT INTO t (a) SELECT a FROM u ORDER BY a DESC;
