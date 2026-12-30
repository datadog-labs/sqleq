-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-gather
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: proved-gather
-- expect cvc5: proved-gather
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather
-- origin: the gather rule read by the provers: the unnest side lists the target columns in another order and selects the
--   call's columns in that order
-- argument: each column of the call still reaches the target column of its VALUES column
CREATE TABLE t (a integer, b text);
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (b, a) SELECT u.b, u.a FROM unnest($1::integer[], $2::text[]) AS u (a, b);
