-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #211: one locked subquery spelled two ways, with other aliases and another select list under
--   EXISTS. The two are compared by the plan each lowers to on its own, which holds neither
-- argument: the two subqueries differ in what they call their tables and in a select list EXISTS does not read,
--   so they return, and lock, the same rows, and both statements delete the rows of q with those ids
CREATE TABLE q (id int PRIMARY KEY, state text, created_at timestamptz);
CREATE TABLE seen (qid int, at timestamptz);
DELETE FROM q WHERE id IN (
  SELECT ri.id FROM q ri WHERE NOT EXISTS (SELECT s.qid FROM seen s WHERE s.qid = ri.id)
  ORDER BY ri.id LIMIT $1 FOR UPDATE SKIP LOCKED);
DELETE FROM q r USING (
  SELECT ri2.id FROM q ri2 WHERE NOT EXISTS (SELECT 1 FROM seen x WHERE x.qid = ri2.id)
  ORDER BY ri2.id LIMIT $1 FOR UPDATE SKIP LOCKED) v WHERE r.id = v.id;
