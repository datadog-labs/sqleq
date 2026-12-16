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
-- origin: issue #315: a set-returning function under IN was refused wherever it stood, so a pair that
--   differs by a DISTINCT under the IN and a pair of parentheses was not decided
-- argument: IN reads which values the subquery returns, and DISTINCT does not change which; the
--   parentheses group what AND groups already
CREATE TABLE docs (id int PRIMARY KEY, owner_id int, labels jsonb);
SELECT id FROM docs WHERE owner_id = $1 AND $2::text IN (SELECT jsonb_array_elements(labels) ->> $3);
SELECT id FROM docs WHERE (owner_id = $1 AND $2::text IN (SELECT DISTINCT jsonb_array_elements(labels) ->> $3));
