-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a row ordering reads the fields from the left and is decided by the first pair that is
--   not two equal values, NULL where one of that pair is (docs/SOUNDNESS.md, "A row is not a
--   scalar")
-- argument: the first pair of fields that is not two equal values decides both: where one of it is
--   NULL both sides are NULL, and otherwise that pair is > on one side exactly where it is not on
--   the other; two rows equal in every field are <= and not >
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
SELECT id FROM t WHERE NOT ((a, c) > ($1, $2));
SELECT id FROM t WHERE (a, c) <= ($1, $2);
