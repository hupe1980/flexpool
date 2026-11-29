+++
title = "Internal error"
description = "Something failed inside the daemon. No detail is returned to protect the system; the full cause is in the daemon log under this request id."
[extra]
status = 500
+++

Something failed inside the daemon. No detail is returned to protect the system; the full cause is in the daemon log under this request id.

## What to do

Operators: search the log for the `request_id`. Everyone else: retry later and report the `request_id` if it persists.
