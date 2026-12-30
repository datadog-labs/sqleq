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
-- catalog: inferred-seeded
-- origin: the table of a call is the same one wherever the call is written in a statement
--   (src/unnest.rs)
-- argument: AND commutes, and the two subqueries name the same column of the same call
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[])) AND b = $2;
SELECT id FROM t WHERE b = $2 AND a IN (SELECT u FROM unnest($1::integer[]) AS u);
