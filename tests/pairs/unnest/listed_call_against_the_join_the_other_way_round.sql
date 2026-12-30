-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs)
-- argument: Postgres returns each row of the SELECT once for each row the calls of its list return,
--   which is that row joined with the rows of one call over their arrays, in either order and with
--   the filter under it
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id, unnest($1::integer[]) AS x FROM t WHERE a > 0;
SELECT s.id, u.x FROM unnest($1::integer[]) AS u (x) JOIN (SELECT id FROM t WHERE a > 0) AS s ON true;
