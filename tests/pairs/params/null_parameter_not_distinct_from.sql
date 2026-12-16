-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #382: = and IS NOT DISTINCT FROM agree for every value of the parameter and not for NULL
-- witness: t = {(2, NULL)}, $1 = NULL: A returns no row, B returns row 2
CREATE TABLE t (id int PRIMARY KEY, a int);
SELECT id FROM t WHERE a = $1;
SELECT id FROM t WHERE a IS NOT DISTINCT FROM $1;
