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
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). What is stored is compared as
--   values are
-- argument: 2.0 and 2.00 are one numeric value
CREATE TABLE n (k integer PRIMARY KEY, v numeric);
WITH w AS (UPDATE n SET v = 2.0 WHERE k = 1 RETURNING v) SELECT v FROM w;
WITH w AS (UPDATE n SET v = 2.00 WHERE k = 1 RETURNING v) SELECT v FROM w;
