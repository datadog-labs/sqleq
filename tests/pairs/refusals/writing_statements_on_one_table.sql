-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: one table written by two statements of one statement is refused, not lowered
--   (docs/SOUNDNESS.md, "Several statements that write"): which write of a row stands is by
--   rules the reduction does not read
-- witness: t = {(1, 5, 1)}: A leaves (1, 9, 1), the UPDATE of the statement itself standing
--   over the DELETE of its binding; B leaves no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE id = 1) UPDATE t SET a = 9 WHERE id = 1;
WITH w AS (UPDATE t SET a = 9 WHERE id = 1) DELETE FROM t WHERE id = 1;
