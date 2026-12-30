-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the rows of a call are tied to `= ANY` over its array and to nothing else the statement
--   asks of the parameter (src/unnest.rs): a pair the plan cannot decide
-- argument: where a equals some element of the array the array has an element, so its cardinality
--   is above 0
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a = ANY($1::integer[]) AND cardinality($1::integer[]) > 0;
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[]));
