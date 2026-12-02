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
-- origin: #351. The DDL sets a search path that puts `s` first, so a bare `p` is `s.p`. The `SET`
--   was not read, and the bare name was the table declared bare, with its key
-- witness: s.p = {(7), (7)}: under that path A returns 7 once, B twice
CREATE TABLE p (k INTEGER PRIMARY KEY);
CREATE TABLE s.p (k INTEGER);
SET search_path = s, public;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
