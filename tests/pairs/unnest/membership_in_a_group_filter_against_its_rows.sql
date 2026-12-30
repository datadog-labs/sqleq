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
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs); a HAVING over a
--   grouping key is such a position
-- argument: a group is kept where its key equals some element of the array, which is where the key
--   is IN the call's rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT a, count(*) FROM t GROUP BY a HAVING a = ANY($1::integer[]);
SELECT a, count(*) FROM t GROUP BY a HAVING a IN (SELECT * FROM unnest($1::integer[]));
