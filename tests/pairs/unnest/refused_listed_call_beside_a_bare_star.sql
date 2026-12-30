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
--   computes its list row by row, and is refused elsewhere (src/unnest.rs, docs/SOUNDNESS.md): a
--   bare `*` would read the call's columns with the FROM's
-- witness: t = {(1, 1, 'x')}, $1 = '{}': A returns nothing, B (1, 1, 'x', NULL)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT *, unnest($1::integer[]) AS x FROM t;
SELECT t.*, u.x FROM t LEFT JOIN unnest($1::integer[]) AS u (x) ON true;
