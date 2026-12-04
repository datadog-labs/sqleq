-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a DECIMAL holds 65 digits, 30 of them after the point, and MySQL keeps what fits of a
--   result that needs more: owed + rate loses the digits of rate. The plan's numbers are exact. The
--   dialect refuses a sum, a difference, a CASE, a COALESCE, a SUM and a set operation whose result
--   may not fit a DECIMAL
-- witness: ledger = {(1, 10000000000000000000000000000000000000000000000000000000000000000,
--   0.000000000000000000000000000001)}: owed + rate is owed to MySQL, so A returns nothing, and B
--   returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE ledger (id INT PRIMARY KEY, owed DECIMAL(65,0) NOT NULL, rate DECIMAL(65,30) NOT NULL);
SELECT id FROM ledger WHERE owed + rate > owed;
SELECT id FROM ledger WHERE rate > 0;
