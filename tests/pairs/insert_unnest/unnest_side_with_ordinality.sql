-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather
-- origin: the gather rule read by the provers: a call of unnest WITH ORDINALITY is not the call
--   the rule binds, and the pair stays refused
-- argument: the ordinality is a column the unnest side does not store, and its other two columns
--   are the arrays' elements row by row, which under the gather rule are the VALUES rows
CREATE TABLE t (a integer, b text);
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (a, b) SELECT u.a, u.b FROM unnest($1::integer[], $2::text[]) WITH ORDINALITY AS u (a, b, n);
