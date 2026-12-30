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
-- origin: unnest of a parameter's array in a FROM is a scan of a table the plan declares for the
--   call, the same table under every spelling of the call (src/unnest.rs)
-- argument: `SELECT *` and the alias `u` both name the call's one column, and `int` is `integer`
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[]));
SELECT id FROM t WHERE a IN (SELECT u FROM unnest($1::int[]) AS u);
