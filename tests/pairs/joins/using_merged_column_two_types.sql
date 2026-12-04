-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #385: the merged column of c(k integer) JOIN d(k numeric) USING (k) has the common
--   type numeric, and was read as the left side's integer column, so k / 2 and c.k / 2 were one plan
-- witness: c = {(1)}, d = {(1)}: A yields 0.5, B yields 0
CREATE TABLE c (k INTEGER NOT NULL);
CREATE TABLE d (k NUMERIC NOT NULL);
SELECT k / 2 FROM c JOIN d USING (k);
SELECT c.k / 2 FROM c JOIN d USING (k);
