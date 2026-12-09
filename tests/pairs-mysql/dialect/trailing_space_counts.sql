-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: the dialect's collation does not pad (NO PAD): a trailing space is part of the string. Under a
--   PAD SPACE collation this pair would be equivalent; it must not be proved here
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: A returns the row, and B none

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE name = 'ann';
SELECT id FROM staff WHERE name = 'ann ';
