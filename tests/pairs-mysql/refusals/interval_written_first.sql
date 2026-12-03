-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL reads what follows an INTERVAL written before the date as the date: `INTERVAL 1 DAY
--   + joined <=> NULL` is `INTERVAL 1 DAY + (joined <=> NULL)`, a day after the integer 0 or 1,
--   which is no date, and NULL. The parser reads `(INTERVAL 1 DAY + joined) <=> NULL`, and read
--   that way the pair is equivalent. The dialect refuses an INTERVAL before the date
-- witness: staff = {(1, NULL, NULL, NULL, NULL)}: A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE INTERVAL 1 DAY + joined <=> NULL;
SELECT id FROM staff WHERE joined IS NULL;
