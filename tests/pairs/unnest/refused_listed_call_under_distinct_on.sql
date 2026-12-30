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
--   DISTINCT ON picks among the rows the call has returned
-- witness: t = {(1, 1, 'x')}, $1 = {1,2}: A returns (1, 1), B that and (1, 2)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT DISTINCT ON (id) id, unnest($1::integer[]) AS x FROM t ORDER BY id, x;
SELECT t.id, u.x FROM t, unnest($1::integer[]) AS u (x) ORDER BY t.id, u.x;
