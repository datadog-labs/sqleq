-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a row IS DISTINCT FROM another where some field is distinct from its partner, and is
--   never NULL (docs/SOUNDNESS.md, "A row is not a scalar"); IS NOT DISTINCT FROM is its negation,
--   every field not distinct from its partner
-- argument: neither comparison is ever NULL, so the negation of one is the other: no field is
--   distinct from its partner where each is not distinct from it
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
DELETE FROM t WHERE NOT ((a, b) IS DISTINCT FROM ($1, $2));
DELETE FROM t WHERE a IS NOT DISTINCT FROM $1 AND b IS NOT DISTINCT FROM $2;
