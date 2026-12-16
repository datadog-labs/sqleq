# Pinned pairs, written in MySQL

Each `.sql` file here is a pair headed `-- dialect: mysql`, with a truth that is a claim about
**MySQL 8.4** under its default `sql_mode` and the collation `utf8mb4_0900_bin`, and with what every
axis said about it when it was last reviewed. They are read and checked exactly as the pairs in
[`tests/pairs`](../pairs/README.md) are, and that file says what a directive, a pinned word and a
failure mean. This one says what is different here.

[SOUNDNESS.md](../../docs/SOUNDNESS.md#a-pair-written-in-mysql) states what the frontend reads of
MySQL and what it refuses. These pairs are that section, held in place:

| directory | its pairs | what a failure there means |
|---|---|---|
| `shared/` | the subset the two dialects read alike: joins, `IN`, `EXISTS`, aggregates, `GROUP BY` positions, `CASE`, `COALESCE`, set operations, typed date literals, decimals | the MySQL reader lost, or changed, something the Postgres one has |
| `dialect/` | what MySQL reads otherwise and the plan states: a `NULL` sorts first, a string in double quotes, a column named in any case, strings equal only when identical, a condition as the integer 1 or 0 and a number as a condition, a date written out compared with a date, and moved by days, MySQL's dates moved by days and counted (`DATE_ADD`, `DATE_SUB`, `± INTERVAL n DAY`, `DATEDIFF`, `DATE`), a column one value in each group by a `UNIQUE` key of `NOT NULL` columns or by an equality, a select alias named in `HAVING`, MySQL's `DIV`, `%` and `MOD`, its `/` and `AVG` (as `SUM` over `COUNT`) shown as a select item, and its `ROUND`, of a division written in the call, of an integer and of a `DECIMAL`; and what only MySQL spells and both dialects have: `IFNULL`, `IF`, `ISNULL`, `<=>`, `CONCAT` over strings, `JOIN` without `ON`, `LIMIT a, b` | the plan states PostgreSQL's reading of one of them, or another operation than the spelling means to MySQL |
| `constraints/` | a `CHECK` MySQL enforces, carried to the cvc5 axes as the rows it refuses, and one it does not, or that MySQL computes otherwise than the plan, left out; a `FOREIGN KEY` MySQL enforces between columns of one type, carried as a reference, and a `REFERENCES` on a column, which MySQL ignores. Only these pairs carry `cvc5` and `cvc5-bounded` pins, and CI's `cvc5` job runs them | a constraint lost on its way to cvc5, or one carried that MySQL does not hold every row to |
| `refusals/` | one pair for each construct MySQL gives another meaning than the plan's operator of that name, or than the parser gives the text, most of them **equivalent as PostgreSQL reads them and not as MySQL does** | the frontend started lowering one. A proof there is a false one; a pair of that directory which is equivalent to MySQL is there so that the day its construct is read, its pin moves and the reading is reviewed. |

## Running them

```sh
# The frontend and the provers need nothing MySQL: the pair's header names the dialect.
sqleq-check --expect pinned --axes frontend,sqleq-solver tests/pairs-mysql
# The fuzz axis runs each pair on a MySQL 8.4 server. It needs a sqleq-fuzz built with the
# `mysql` feature, and a server named by SQLEQ_MYSQL_URL (docs/fuzz.md says how to start one).
cargo build --release --features mysql
SQLEQ_MYSQL_URL=mysql://root:…@127.0.0.1:3306 \
  sqleq-check --expect pinned --axes frontend,fuzz,sqleq-solver tests/pairs-mysql
# QED reads the plan, where every name MySQL reads otherwise is refused or renamed:
sqleq-check --expect pinned --axes qed tests/pairs-mysql
# The cvc5 axes, on the pairs that carry their pins (tools/build_cvc5.sh builds sqleq-cvc5):
sqleq-check --expect pinned --axes frontend,cvc5,cvc5-bounded tests/pairs-mysql/constraints
```

`sqleq-check` names the engine to `sqleq-fuzz` from the pair's dialect and from nothing else: a
pair written in MySQL is never run on Postgres, and a `sqleq-fuzz` built without the feature
answers `error` here, not a verdict about another server.

Two axes do not read MySQL and say so without being run: `lean` answers `unsupported`, and so does
`sqlsolver-jvm`, whose fork parses the text of the pair as PostgreSQL. `--dialect` is refused with
`--expect pinned`: a pin names its dialect in the file.

## Adding a pair

The steps of [`tests/pairs`](../pairs/README.md#adding-a-pair), and three more:

1. **Write the pair by hand**, on the invented schema the others share (`team`, `staff`). No pair
   here comes from a benchmark, a corpus or a submission. A pair about a column the two tables do
   not have (a `DECIMAL` of 65 digits, a `DATE` declared `NOT NULL`) declares one more table for
   it.
2. **Check the truth on a MySQL 8.4 server** with the session `sqleq-fuzz` uses
   ([docs/fuzz.md](../../docs/fuzz.md#the-mysql-engine)), not on Postgres and not from the manual:
   run both sides on the instance the `witness:` gives, or on a few that the `argument:` covers.
3. **For a construct the frontend refuses, pin the pair that PostgreSQL would call equivalent** where
   there is one. Its `expect frontend: refuse:unsupported` is the whole point, and a prover's
   `no-plan` beside it.

## Last review on every axis

* **frontend**, **sqleq-solver** — this tree, the solver on Z3 5.1.0.
* **fuzz** — `sqleq-fuzz --engine mysql` of this tree on MySQL 8.4.13, the version CI's `mysql`
  job pins.
* **cvc5**, **cvc5-bounded** (`constraints/` only) — `sqleq-cvc5` of this tree on the cvc5
  `tools/build_cvc5.sh` pins.
