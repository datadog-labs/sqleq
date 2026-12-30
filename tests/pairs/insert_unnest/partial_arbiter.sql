-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive-gather
-- expect fuzz: no-counterexample-gather
-- expect qed: no-plan
-- expect sqleq-solver: proved-literal-gather
-- expect cvc5: proved-literal-gather
-- expect lean: proved-gather
-- catalog: inferred-seeded
-- binding: gather
-- origin: issue #212: a conflict target with a WHERE predicate, which infers a partial unique index as the
--   arbiter, was refused by name. A predicate of IS [NOT] NULL tests is now compared with the index's
-- argument: both sides name the same arbiter, the partial unique index on a where b is null; under the gather
--   rule they propose the same rows in the same order, so the same rows conflict and are updated
CREATE TABLE w (a int, b text, c text);
CREATE UNIQUE INDEX w_a_live ON w (a) WHERE b IS NULL;
INSERT INTO w (a, b, c) VALUES ($1, $2, $3), ($4, $5, $6) ON CONFLICT (a) WHERE b IS NULL DO UPDATE SET c = excluded.c;
INSERT INTO w (a, b, c) SELECT * FROM unnest($1::int[], $2::text[], $3::text[]) ON CONFLICT (a) WHERE b IS NULL DO UPDATE SET c = excluded.c;
