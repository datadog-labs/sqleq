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
-- catalog: inferred-seeded
-- origin: a call of unnest in a select list is read as the call in the FROM only where the SELECT
--   computes its list row by row, and is refused elsewhere (src/unnest.rs, docs/SOUNDNESS.md):
--   Postgres aggregates first and expands the call after, where a product in the FROM would be
--   aggregated with the rows
-- witness: t empty, $1 = {1}: A returns (0, 1), B nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT count(*) AS n, unnest($1::integer[]) AS x FROM t;
SELECT count(*) AS n, u.x FROM t, unnest($1::integer[]) AS u (x) GROUP BY u.x;
