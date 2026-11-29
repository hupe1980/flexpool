+++
title = "Request timed out"
description = "The request took longer than `http.request_timeout_secs` (default 30 s) and was abandoned."
[extra]
status = 408
+++

The request took longer than `http.request_timeout_secs` (default 30 s) and was abandoned.

## What to do

Retry once. If it recurs, look up the `request_id` in the daemon log to see what was slow.
