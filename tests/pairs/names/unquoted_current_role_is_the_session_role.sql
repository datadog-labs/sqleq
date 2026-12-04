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
-- origin: issue #372: the parser read an unquoted current_role as a name and resolution found the
--   column "current_role", so the two queries were one plan; Postgres compares owner with the
--   session's role in the first
-- witness: t = {(1, <the session's role>, 'x')}: A yields 1, B no row
CREATE TABLE t (id INTEGER PRIMARY KEY, owner TEXT NOT NULL, "current_role" TEXT NOT NULL);
SELECT id FROM t WHERE owner = current_role;
SELECT id FROM t WHERE owner = "current_role";
