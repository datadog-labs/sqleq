-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #510: cvc5 found the database and did not say what `$1` is bound to, so its model was a
--   candidate
-- witness: orders = {(1, 0)}, $1 = 0: A returns no row, B returns 1
CREATE TABLE orders (id INTEGER NOT NULL, total INTEGER NOT NULL, UNIQUE (id));
SELECT id FROM orders WHERE total > $1;
SELECT id FROM orders WHERE total >= $1;
