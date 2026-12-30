-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a join with the rows of an array repeats a row of t once for each element equal to it,
--   and DISTINCT over t's key undoes that (src/unnest.rs)
-- argument: id is t's key, so the DISTINCT join returns each row of t that some element equals
--   once, which is what IN returns
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT DISTINCT t.id FROM t JOIN unnest($1::integer[]) AS u (x) ON u.x = t.a;
SELECT t.id FROM t WHERE t.a IN (SELECT x FROM unnest($1::integer[]) AS u (x));
