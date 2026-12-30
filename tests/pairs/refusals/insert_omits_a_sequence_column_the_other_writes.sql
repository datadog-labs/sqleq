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
-- origin: a column one INSERT writes and the other leaves out is compared only where the DDL
--   states one value for it, which a sequence's next value is not (docs/SOUNDNESS.md)
-- witness: t = {}, the sequence fresh: A adds (5, 1), B adds (1, 1)
create table "t" ("id" SERIAL, "a" INTEGER);
INSERT INTO t (id, a) VALUES (5, 1);
INSERT INTO t (a) VALUES (1);
