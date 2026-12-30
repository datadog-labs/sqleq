-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: an INSERT of three rows, two of them holding a query, against the same rows in another
--   order under another column order: the bag of rows added is the same
-- argument: both add (1, max(a)), (2, 5) and (3, min(b)); no column draws a value and no
--   clause reads the rows, so their order does not show
create table "t" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES (1, (SELECT max(a) FROM u)), (2, 5), (3, (SELECT min(b) FROM u));
INSERT INTO t (v, k) VALUES ((SELECT min(b) FROM u), 3), ((SELECT max(a) FROM u), 1), (5, 2);
