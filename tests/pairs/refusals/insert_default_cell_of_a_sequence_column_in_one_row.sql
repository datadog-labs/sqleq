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
-- origin: a VALUES cell DEFAULT in a column that holds a value in another row is read by itself,
--   and only where the DDL states one value for its column, which a sequence's next value is not
--   (docs/SOUNDNESS.md)
-- witness: t = {}, the sequence fresh: A adds (1, 1) and (5, 2), B adds (4, 1) and (5, 2)
create table "t" ("id" SERIAL, "a" INTEGER);
INSERT INTO t (id, a) VALUES (DEFAULT, 1), (5, 2);
INSERT INTO t (id, a) VALUES (4, 1), (5, 2);
