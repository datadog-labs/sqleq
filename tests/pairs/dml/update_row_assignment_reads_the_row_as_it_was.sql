-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: SET (a, b) = (x, y) assigns each column the field at its place, every field read off the
--   row as it was (docs/SOUNDNESS.md, "A row assignment is the assignments of its fields"); the
--   near miss: the second field is not read off the row the first assignment left
-- witness: t = {(1, 1, 'x', 5)}, $1 = 1: A stores a = 5 and c = 1, and B stores a = 5 and leaves c
--   = 5
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
UPDATE t SET (a, c) = (c, a) WHERE id = $1;
UPDATE t SET a = c WHERE id = $1;
