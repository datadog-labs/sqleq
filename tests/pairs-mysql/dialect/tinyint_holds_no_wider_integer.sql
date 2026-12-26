-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- cvc5-bound: 3
-- origin: issue #470: sqleq-cvc5 answered `model` with a row whose n is 128, which MySQL refuses
--   (out of range value for column 'n'); the text the catalog reads says INT of every integer
--   type, and the plan now says each column's own width
-- argument: a TINYINT column stores no integer above 127, so n + n is at most 254

CREATE TABLE step (id INT PRIMARY KEY, n TINYINT);
SELECT id FROM step WHERE n + n > 254;
SELECT id FROM step WHERE 1 = 0;
