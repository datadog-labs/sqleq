-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: sqleq-cvc5 answered `model` with a row whose n is 32768, which PostgreSQL
--   refuses (smallint out of range); a model's integers are now within their column's type
-- argument: a SMALLINT column stores no integer above 32767

CREATE TABLE step (id INTEGER PRIMARY KEY, n SMALLINT);
SELECT id FROM step WHERE n > 32767;
SELECT id FROM step WHERE 1 = 0;
