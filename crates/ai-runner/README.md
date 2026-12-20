# cfa4-ai-runner

AI-F2 WP4b (L5). Runs one AI job through its phases with every change written to the `ai` schema
first, and runs the model in a `cfa4-ai-workers` process.

- one claim per attempt (`pending` to `preparing_model`): two runners never start the worker twice;
- the licence flag reaches the worker only from `ai.license_acceptance`;
- worker crash, out of memory, timeout and cancel are recorded kinds;
- a database error is an error value; `Runner::recover` settles the jobs a vanished supervisor left
  in the middle (failed as `worker_crash`, a new attempt up to 3).

The gate tests (`tests/gate.rs`) need a PostgreSQL (`cfa4_store::testdb`) and use scripted workers.
