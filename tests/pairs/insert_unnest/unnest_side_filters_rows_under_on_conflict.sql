-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather
-- origin: the gather rule read by the provers: a query over the call is a bag of rows, and under
--   ON CONFLICT the order of a source is observable, so the pair stays refused
-- witness: rows (0, 'x'), (1, 'y') into an empty table: the VALUES side stores both, the unnest
--   side (1, 'y') alone
CREATE TABLE t (a integer PRIMARY KEY, b text);
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4) ON CONFLICT (a) DO NOTHING;
INSERT INTO t (a, b) SELECT u.a, u.b FROM unnest($1::integer[], $2::text[]) AS u (a, b) WHERE u.a > 0 ON CONFLICT (a) DO NOTHING;
