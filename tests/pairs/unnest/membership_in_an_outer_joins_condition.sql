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
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs); an outer join's
--   ON is such a position: a row whose ON is not TRUE is null-extended
-- argument: the two ON conditions are TRUE for the same pairs of rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT t.id, s.id FROM t LEFT JOIN t AS s ON s.a = t.a AND s.id = ANY($1::bigint[]);
SELECT t.id, s.id FROM t LEFT JOIN t AS s ON s.a = t.a AND s.id IN (SELECT * FROM unnest($1::bigint[]));
