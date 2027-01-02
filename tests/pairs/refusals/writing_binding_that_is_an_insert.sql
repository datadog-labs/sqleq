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
-- origin: an INSERT in a WITH binding is refused, not lowered (docs/SOUNDNESS.md, "A `WITH`
--   binding that writes"). The two return the same rows and leave two tables
-- witness: u empty: both return 7; A leaves (7, 2) and B leaves (7, 3)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (INSERT INTO u VALUES (7, 2) RETURNING k) SELECT k FROM w;
WITH w AS (INSERT INTO u VALUES (7, 3) RETURNING k) SELECT k FROM w;
