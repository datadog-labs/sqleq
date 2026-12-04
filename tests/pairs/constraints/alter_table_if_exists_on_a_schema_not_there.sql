-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #368: an ALTER TABLE IF EXISTS on a name in a schema that is not there, which
--   Postgres skips, was applied to the bare table and gave it a key
-- witness: p = {(7), (7)}: A yields 7 once, B twice
CREATE TABLE p (id INTEGER NOT NULL);
ALTER TABLE IF EXISTS nosuch.p ADD PRIMARY KEY (id);
SELECT DISTINCT id FROM p;
SELECT id FROM p;
