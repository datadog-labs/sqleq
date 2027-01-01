-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: the goals of two statements that write the same tables are matched by the table,
--   whichever statement of each writes it (docs/SOUNDNESS.md, "Several statements that write")
-- witness: t = {(1, 5, 1)}, u = {}: A deletes the row of t and B leaves it
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1) DELETE FROM u WHERE x = 9;
WITH w AS (DELETE FROM u WHERE x = 9) DELETE FROM t WHERE b = 2;
