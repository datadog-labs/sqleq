-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: `= ANY` over a parameter's array, where only whether it is TRUE is read, is IN over the
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs); an aggregate's
--   FILTER is such a position
-- argument: the aggregate is given the rows whose condition is TRUE, and the two conditions are
--   TRUE for the same rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT count(*) FILTER (WHERE a = ANY($1::integer[])), count(*) FROM t;
SELECT count(*) FILTER (WHERE a IN (SELECT * FROM unnest($1::integer[]))), count(*) FROM t;
