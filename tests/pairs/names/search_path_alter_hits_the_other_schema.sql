-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:schema
-- expect fuzz: error
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #351. Under the path the DDL sets, the `ALTER TABLE` gives its key to `s.p`. The `SET`
--   was not read, so the key went to the table declared bare, which a bare `p` reads once the path
--   is set back
-- witness: p = {(7), (7)}: the table in public has no key, so A returns 7 once and B twice
CREATE TABLE p (k INTEGER NOT NULL);
CREATE TABLE s.p (k INTEGER NOT NULL);
SET search_path = s, public;
ALTER TABLE p ADD PRIMARY KEY (k);
SET search_path = public;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
